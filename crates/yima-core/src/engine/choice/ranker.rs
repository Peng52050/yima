//! 接上的选词模型与它的缓存。

use std::cell::RefCell;
use std::sync::Arc;

use super::worker::ChoiceWorker;
use super::{CharTable, ChoiceModel, ChoiceRequest, ChoiceTier, ComposeRequest, MarksRequest};
use crate::Query;
use crate::engine::rescoring::WakeSlot;

/// 选词重排前 `Query` 快照的匹配守卫：只有所有会影响词图与重排前候选的状态均未变化时才复用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotGuard {
    pub typed: String,
    pub cursor: usize,
    pub single_chars: bool,
    pub english_mode: bool,
    pub held: String,
    pub aux_active: bool,
    pub choice_tier: ChoiceTier,
    pub context: String,
    pub blocked_len: usize,
    pub custom_phrases_len: usize,
}

/// Round 1 投出 `Job::Score` 前留存的词图结果快照，供 Round 2 分数回来后跳过重复词图计算。
pub(crate) struct PreRerankSnapshot {
    pub guard: SnapshotGuard,
    pub request: ChoiceRequest,
    pub query: Query,
    pub corrected_alternates: Vec<String>,
    pub reranked_texts: Vec<String>,
}

/// 字分布最多缓存几张：打平的切分一次查询要比两三种，回退删字时前一段输入的表还用得上。
const TABLES: usize = 8;

/// 接上的选词模型：同步对齐用的模型、后台线程，和最近一页的分。
pub(crate) struct ChoiceRanker {
    pub model: Arc<dyn ChoiceModel>,
    pub worker: ChoiceWorker,

    /// 最近打好分的一页；候选窗里一次只有一页要排，留一条就够。
    pub scored: RefCell<Option<(ChoiceRequest, Vec<f32>, u64)>>,

    /// 查询时还没分、等壳在停顿后送去后台的那页。
    pub wanted: RefCell<Option<ChoiceRequest>>,

    /// 算好的字分布，新的在后；`None` 是模型出不了，也记下免得再算。
    tables: RefCell<Vec<(String, Option<Arc<CharTable>>)>>,

    /// 查询时还没有字分布、等壳送去后台的输入。
    pub compose_wanted: RefCell<Vec<ComposeRequest>>,

    /// 最近一次预测出的上下文标点结果。
    pub marks_scored: RefCell<Option<(MarksRequest, Vec<String>)>>,

    /// 查询时还没预测标点、等壳送去后台的请求。
    pub marks_wanted: RefCell<Option<MarksRequest>>,

    /// Round 1 等分数回来期间留存的重排前 `Query` 快照（一次性消费，状态变化或新字分布到达即清空）。
    pending_snapshot: RefCell<Option<PreRerankSnapshot>>,
}

impl ChoiceRanker {
    pub fn new(model: Arc<dyn ChoiceModel>, wake: WakeSlot) -> Self {
        Self {
            worker: ChoiceWorker::spawn(model.clone(), wake),
            model,
            scored: RefCell::new(None),
            wanted: RefCell::new(None),
            tables: RefCell::new(Vec::new()),
            compose_wanted: RefCell::new(Vec::new()),
            marks_scored: RefCell::new(None),
            marks_wanted: RefCell::new(None),
            pending_snapshot: RefCell::new(None),
        }
    }

    pub fn cancel(&self) {
        self.worker.invalidate();
        self.clear_snapshot();
        self.scored.borrow_mut().take();
        self.wanted.borrow_mut().take();
        self.tables.borrow_mut().clear();
        self.compose_wanted.borrow_mut().clear();
        self.marks_scored.borrow_mut().take();
        self.marks_wanted.borrow_mut().take();
    }

    pub fn save_snapshot(&self, snapshot: PreRerankSnapshot) {
        *self.pending_snapshot.borrow_mut() = Some(snapshot);
    }

    pub fn clear_snapshot(&self) {
        *self.pending_snapshot.borrow_mut() = None;
    }

    /// 仅当守卫完全一致、且后台打分结果已就绪并匹配同一份 `ChoiceRequest` 时消费快照；否则顺手清掉。
    pub fn take_ready_snapshot(
        &self,
        guard: &SnapshotGuard,
    ) -> Option<(Query, Vec<String>, Vec<String>)> {
        let snapshot = self.pending_snapshot.borrow_mut().take()?;
        if snapshot.guard != *guard {
            return None;
        }
        let matches_scored = self
            .scored
            .borrow()
            .as_ref()
            .is_some_and(|(req, _, _)| *req == snapshot.request);
        if !matches_scored {
            return None;
        }
        Some((
            snapshot.query,
            snapshot.corrected_alternates,
            snapshot.reranked_texts,
        ))
    }

    /// 这页的分与打分花的毫秒数。
    pub fn cached(&self, request: &ChoiceRequest) -> Option<(Vec<f32>, u64)> {
        self.scored
            .borrow()
            .as_ref()
            .filter(|(scored, _, _)| scored == request)
            .map(|(_, logits, ms)| (logits.clone(), *ms))
    }

    /// 上下文标点预测缓存。
    pub fn marks_cached(&self, request: &MarksRequest) -> Option<Vec<String>> {
        self.marks_scored
            .borrow()
            .as_ref()
            .filter(|(scored, _)| scored == request)
            .map(|(_, marks)| marks.clone())
    }

    /// 这段输入的字分布：算过就给（外层 `None` 是还没算）。
    pub fn table(&self, key: &str) -> Option<Option<Arc<CharTable>>> {
        self.tables
            .borrow()
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, table)| table.clone())
    }

    pub fn insert_table(&self, key: String, table: Option<Arc<CharTable>>) {
        let mut tables = self.tables.borrow_mut();
        tables.retain(|(k, _)| *k != key);
        tables.push((key, table));
        if tables.len() > TABLES {
            tables.remove(0);
        }
    }
}
