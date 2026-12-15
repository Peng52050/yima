//! 异步候选填充不得挤走固定短语，而优先入口按模型顺序去重。
use super::{CandidateLayout, Cell};
use crate::{Candidate, CandidateKind};

fn candidate(text: &str, kind: CandidateKind) -> Candidate {
    Candidate {
        text: text.into(),
        kind,
        syllables: Vec::new(),
        reading: None,
        translation: None,
        aux_code: None,
    }
}

#[test]
fn late_cloud_candidates_fill_tail_without_moving_fixed_phrase() {
    let local = vec![
        candidate("首选", CandidateKind::Chinese),
        candidate("固定", CandidateKind::Custom(2)),
        candidate("余项", CandidateKind::Chinese),
    ];
    let mut layout = CandidateLayout::new(local, 3, 2);
    assert_eq!(
        layout.set_cloud(vec![
            candidate("云词", CandidateKind::Cloud),
            candidate("固定", CandidateKind::Cloud)
        ]),
        1
    );
    assert_eq!(layout.candidate(0).unwrap().text, "首选");
    assert_eq!(layout.candidate(1).unwrap().text, "固定");
    assert!(matches!(layout.page(0)[2], Cell::Cloud(word) if word.text == "云词"));
    assert_eq!(layout.candidate(3).unwrap().text, "余项");
}

#[test]
fn cloud_first_deduplicates_without_consuming_fixed_slots() {
    let local = vec![
        candidate("重复", CandidateKind::Chinese),
        candidate("固定", CandidateKind::Custom(2)),
    ];
    let mut layout = CandidateLayout::new(local, 3, 2);
    let words = ["固定", "重复", "重复", "第三"].map(|word| candidate(word, CandidateKind::Cloud));
    assert_eq!(layout.set_cloud_first(words.into()), 2);
    assert!(layout.cloud_first());
    assert_eq!(
        layout
            .cells()
            .into_iter()
            .map(|cell| cell.candidate().unwrap().text.as_str())
            .collect::<Vec<_>>(),
        ["重复", "固定", "第三"]
    );
}
