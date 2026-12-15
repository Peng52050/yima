//! 不访问网络，验证后台防抖合并与取消。

use std::sync::mpsc;
use std::time::Duration;

use yima_core::{PredictionKind, PredictionRequest};

use super::Worker;
use crate::{PredictConfig, chat_client::ChatClient};

fn request(sequence: u64, kind: PredictionKind) -> PredictionRequest {
    PredictionRequest {
        sequence,
        manual: true,
        kind,
        before: String::new(),
        after: String::new(),
        pinyin: String::new(),
        letters: String::new(),
        syllables: 0,
        candidates: Vec::new(),
        guess: String::new(),
        max_items: 1,
        want_sentence: false,
        text: String::new(),
        source_language: String::new(),
        target_language: String::new(),
    }
}

fn worker() -> (Worker, mpsc::Sender<Option<PredictionRequest>>) {
    let (requests, inbox) = mpsc::channel();
    let (outbox, _) = mpsc::channel();
    let config = PredictConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        ..Default::default()
    };
    let client = ChatClient::new(&config, "local".into()).unwrap();
    (
        Worker::new(inbox, outbox, client, Duration::ZERO, Duration::ZERO),
        requests,
    )
}

#[test]
fn keeps_latest_request_per_kind() {
    let (worker, requests) = worker();
    requests
        .send(Some(request(2, PredictionKind::Translate)))
        .unwrap();
    requests
        .send(Some(request(3, PredictionKind::CandidateTranslation)))
        .unwrap();
    requests
        .send(Some(request(4, PredictionKind::Compose)))
        .unwrap();
    let received = worker
        .wait_for_requests(Some(request(1, PredictionKind::Compose)), None)
        .unwrap();
    assert_eq!(
        received
            .into_iter()
            .map(|item| item.sequence)
            .collect::<Vec<_>>(),
        [3, 2, 4]
    );
}

#[test]
fn cancelling_drops_queued_request() {
    let (worker, requests) = worker();
    requests.send(None).unwrap();
    assert!(
        worker
            .wait_for_requests(Some(request(1, PredictionKind::Compose)), None)
            .is_none()
    );
}
