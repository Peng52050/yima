//! 换页与前后翻：侧栏点一页、工具栏的前后箭头（按看过的页走，跟系统设置一样）。

use super::Settings;
use crate::library::Library;
use crate::message::FieldId;
use crate::page_id::PageId;
use crate::stats::Stats;

impl Settings {
    /// 换到 `page`：按需补存脏输入框、关掉临时状态，仅在脏标记或首次进入时读取磁盘数据（切页零冗余扫盘）。
    pub(super) fn open_page(&mut self, page: PageId) {
        // 仅提交实际发生过编辑的输入框，避免切页空转遍历全量 FieldId::ALL
        let dirty: Vec<FieldId> = self.dirty_fields.drain().collect();
        for id in dirty {
            self.commit(id);
        }
        self.page = page;
        self.recording = None;
        self.close_phrase();
        if page == PageId::Dictionaries && self.library_dirty {
            self.library = Library::scan_for(&self.config);
            self.library_dirty = false;
        }
        if page == PageId::Input {
            if self.schemes_dirty {
                self.library.rescan_schemes_for(&self.config);
                self.refresh_scheme_dict_plan();
                self.schemes_dirty = false;
            } else if self.scheme_dict_plan.is_none() {
                self.refresh_scheme_dict_plan();
            }
        }
        if page == PageId::Stats && self.stats.is_none() {
            self.stats = Some(Stats::load(&self.config.general));
        }
        if page == PageId::Vocabulary && self.vocabulary.is_none() {
            self.open_vocabulary();
        }
    }
}
