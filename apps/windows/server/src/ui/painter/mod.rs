//! 逸码渲染器在 Windows 壳里的落地：字体库 + 渲染器一份，候选窗口与状态条共用（字形缓存共享）。
//! 配置 `[general] renderer = "system"` 时没有它，两个窗口走原来的 GDI 画法（过渡期退路）。

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use yima_platform::{CandidateRenderer, LayoutMode};
use yima_render::{
    FontLibrary, Frame, Layout, Mode, Rendered, RenderedStatus, Renderer, StatusCell, TextSizes,
    Theme, ThemeLibrary, UiFont, system_fonts,
};

use super::layered::backdrop;
use crate::dispatch::RenderSettings;

/// UI 线程上共享的渲染器；`None` = 系统绘制。
pub(super) type SharedPainter = Rc<RefCell<Option<Painter>>>;

pub(super) struct Painter {
    /// 渲染器（字体库随它）。
    renderer: Renderer,

    /// 建它时用的字族名（空为系统字体），设置没变就不重建。
    font: String,

    /// 主题（浅色那一份，画的时候按外观取深浅）。
    theme: Theme,

    /// 竖排窗口在光标上方时倒着排（`[general] vertical_reverse_above`）；只有逸码渲染器画得了。
    pub(super) reverse_above: bool,

    /// 是否启用玻璃态系统模糊材质。
    pub(super) glass_backdrop: bool,

    /// 玻璃态底色不透明度百分比（20–95）。
    pub(super) glass_opacity: u8,
}

pub(super) fn shared_system_fonts() -> Result<Arc<FontLibrary>, yima_render::RenderError> {
    use std::cell::RefCell;
    thread_local! {
        static SYSTEM_FONTS: RefCell<Option<Arc<FontLibrary>>> = const { RefCell::new(None) };
    }
    SYSTEM_FONTS.with(|cell| {
        if let Some(lib) = cell.borrow().as_ref() {
            return Ok(Arc::clone(lib));
        }
        let lib = Arc::new(FontLibrary::system("zh-CN")?);
        *cell.borrow_mut() = Some(Arc::clone(&lib));
        Ok(lib)
    })
}

impl Painter {
    /// `font` 是用户选的字族名，空为系统字体；没装就回到系统字体。字体库加载失败返回 `None`，调用方退回 GDI。
    fn new(font: &str) -> Option<Self> {
        let started = std::time::Instant::now();
        let portable_fonts = register_and_list_portable_fonts();
        let library = if font.is_empty() {
            shared_system_fonts()
        } else {
            let mut files = resolve_family_files(font);
            if files.is_empty() {
                files = system_fonts::family_files(font);
            }
            let ui_font = UiFont {
                family: font.to_owned(),
                files,
            };
            FontLibrary::with_ui_font("zh-CN", &ui_font).map(Arc::new)
        };
        let library = match library {
            Ok(library) => library,
            Err(error) => {
                tracing::warn!(%error, "渲染器字体库加载失败，候选窗口与状态条退回 GDI 绘制");
                return None;
            }
        };
        tracing::info!(
            elapsed = ?started.elapsed(),
            font = library.ui_family(),
            portable_fonts = portable_fonts.len(),
            "候选窗口与状态条使用逸码渲染器"
        );
        let mut renderer = Renderer::new(library);
        renderer.load_extra_fonts(&portable_fonts);
        renderer.set_material_corner_radius(Some(backdrop::CORNER_RADIUS));
        Some(Self {
            renderer,
            font: font.to_owned(),
            theme: Theme::light(),
            reverse_above: false,
            glass_backdrop: true,
            glass_opacity: yima_platform::DEFAULT_GLASS_OPACITY,
        })
    }

    /// 空闲内存裁剪：清空字形位图与整形缓存。
    pub(super) fn trim_idle(shared: &SharedPainter) {
        if let Some(painter) = shared.borrow_mut().as_mut() {
            painter.renderer.clear_cache();
        }
    }

    /// 按设置建 / 换 / 撤渲染器。
    pub(super) fn configure(shared: &SharedPainter, settings: &RenderSettings) {
        let mut painter = shared.borrow_mut();
        match settings.renderer {
            CandidateRenderer::Yima => {
                if painter.as_ref().map(|p| p.font.as_str()) != Some(settings.font.as_str()) {
                    *painter = Self::new(&settings.font);
                }
                // 设置变了才会走到这里（含主题文件的戳），仅解析当前选中的主题，避免加载 148 套外部皮肤
                if let Some(painter) = painter.as_mut() {
                    let (candidate, annotation) = settings.font_sizes;
                    painter.theme = ThemeLibrary::resolve_one(
                        yima_platform::dirs::themes_dir().as_deref(),
                        &settings.theme,
                        false,
                    )
                        .with_text_sizes(TextSizes {
                            candidate: candidate.get(),
                            annotation: annotation.get(),
                        })
                        .with_candidate_weight(settings.candidate_weight)
                        .with_user_font(!settings.font.is_empty())
                        .with_animations(settings.animations)
                        .with_compact(settings.compact_panel)
                        .with_corner_radius(settings.corner_radius.map(f32::from));
                    painter.reverse_above = settings.reverse_above;
                    painter.glass_backdrop = settings.glass_backdrop;
                    painter.glass_opacity = settings.glass_opacity;
                    painter
                        .renderer
                        .load_theme_fonts(&painter.theme, resolve_family_files);
                }
            }
            CandidateRenderer::System => {
                if painter.is_some() {
                    tracing::info!("候选窗口与状态条切回 GDI 绘制");
                    *painter = None;
                }
            }
        }
    }

    /// 画一帧候选窗口；`dpi` 96 为 100%。失败记日志返回 `None`，调用方退回 GDI。
    pub(super) fn render_frame(
        &mut self,
        frame: &Frame,
        layout: LayoutMode,
        dark: bool,
        dpi: u32,
        cue: Option<yima_render::CharacterCue>,
    ) -> Option<Rendered> {
        let layout = match layout {
            LayoutMode::Vertical => Layout::Vertical,
            LayoutMode::Horizontal => Layout::Horizontal,
        };
        let started = std::time::Instant::now();
        self.renderer.set_reduce_motion(reduce_motion());
        let rendered = self
            .renderer
            .render_with_character_cue(frame, layout, &self.theme.with_dark(dark), scale(dpi), cue)
            .inspect_err(|error| tracing::warn!(%error, "候选窗渲染失败"))
            .ok()?;
        tracing::debug!(
            elapsed = ?started.elapsed(),
            width = rendered.content_width,
            height = rendered.content_height,
            "候选窗位图已画"
        );
        Some(rendered)
    }

    /// 这个主题要不要垫系统材质：仅声明了玻璃材质（如 `glass` / `shuishan-glass`）且为圆角的主题才垫，
    /// 避免把纯色卡片主题（如 `zhiyi`）洗成半透明毛玻璃。
    pub(super) fn material_allowed(&self) -> bool {
        self.theme.window_radius() > 0.5 && self.theme.has_material()
    }

    /// 候选窗这一帧能不能垫系统材质（[`backdrop::Backdrop::supported`]）。
    pub(super) fn set_material_support(&mut self, supported: bool) {
        self.renderer.set_material_support(supported);
    }

    /// 动画的下一帧；没有在播的返回 `None`。
    pub(super) fn tick(&mut self) -> Option<Rendered> {
        self.renderer
            .tick()
            .inspect_err(|error| tracing::warn!(%error, "候选窗动画帧渲染失败"))
            .ok()
            .flatten()
    }

    /// 当前主题（浅色那一份），键位提示窗口按它画键盘。
    pub(super) fn theme(&self) -> &Theme {
        &self.theme
    }

    /// 候选窗收起：忘掉上一帧，下次显示不从旧位置过渡。
    pub(super) fn forget(&mut self) {
        self.renderer.forget();
    }

    /// 画状态条；`size` 是设置里的大小（百分比）。
    pub(super) fn render_status(
        &mut self,
        cells: &[StatusCell],
        mode: &Mode,
        dark: bool,
        dpi: u32,
        size: u8,
    ) -> Option<RenderedStatus> {
        let scale = scale(dpi) * f32::from(size) / 100.0;
        self.renderer
            .render_status(cells, mode, &self.theme.with_dark(dark), scale)
            .inspect_err(|error| tracing::warn!(%error, "状态条渲染失败"))
            .ok()
    }
}

/// 系统关了「动画效果」（设置 → 辅助功能 → 视觉效果）：不播过渡。读不到当开着。
fn reduce_motion() -> bool {
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION 往 pvParam 写一个 BOOL。
    let ok = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !enabled.as_bool()
}

/// 点 → 像素的倍数。
fn scale(dpi: u32) -> f32 {
    dpi.max(96) as f32 / 96.0
}

fn is_font_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
}

/// 扫描 `user/fonts/` 下的字体文件，并一次性以 `FR_PRIVATE` 登记到当前进程，免安装即可用于 GDI 回退与自绘渲染器。
fn register_and_list_portable_fonts() -> Vec<PathBuf> {
    static REGISTERED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let Some(dir) = yima_platform::dirs::fonts_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| is_font_file(path))
        .collect();
    files.sort();

    let seen = REGISTERED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = seen.lock() {
        use windows::Win32::Graphics::Gdi::{AddFontResourceExW, FR_PRIVATE};
        use windows::core::HSTRING;
        for path in &files {
            if guard.insert(path.clone()) {
                let wide = HSTRING::from(path.as_os_str());
                let added = unsafe { AddFontResourceExW(&wide, FR_PRIVATE, None) };
                if added > 0 {
                    tracing::info!(font = %path.display(), faces = added, "已加载便携私有字体");
                }
            }
        }
    }
    files
}

/// 优先按文件名从 `user/fonts/` 匹配便携字体，找不到再走系统字族登记。
fn resolve_family_files(family: &str) -> Vec<PathBuf> {
    let needle = family.trim().to_ascii_lowercase();
    if !needle.is_empty() {
        let matched: Vec<PathBuf> = register_and_list_portable_fonts()
            .into_iter()
            .filter(|path| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| {
                        let stem = stem.to_ascii_lowercase();
                        stem == needle || stem.contains(&needle)
                    })
            })
            .collect();
        if !matched.is_empty() {
            return matched;
        }
    }
    system_fonts::family_files(family)
}
