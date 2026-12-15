//! 对固定合成输入逐键评测候选，并记录可比的分位数与候选序列摘要。
//! 不读取用户输入记录、不依赖模型或外部服务。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::hint::black_box;
use std::time::Instant;

use yima_core::{CandidateKind, CustomPhrase, Engine};
use yima_dictionary::Dictionary;

const INPUTS: [&str; 16] = [
    "nihao",
    "zhongguo",
    "shurufa",
    "jintian",
    "tianqi",
    "beijing",
    "shijie",
    "gongzuo",
    "xuexi",
    "zaoshanghao",
    "wanshangquchifan",
    "zhonghuarenmingongheguo",
    "yinyue",
    "xianshihou",
    "hanyu",
    "eg",
];

fn code(mut n: usize) -> String {
    let mut s = String::from("qqx");
    for _ in 0..5 {
        s.push(char::from(b'a' + (n % 26) as u8));
        n /= 26;
    }
    s
}

fn percent(samples: &[u128], p: usize) -> u128 {
    samples[(samples.len() * p).div_ceil(100) - 1]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dict = args
        .next()
        .ok_or("provide the path to a locked base dictionary")?;
    let phrase_count = args.next().map_or(Ok(0), |s| s.parse::<usize>())?;
    let rounds = args.next().map_or(Ok(20), |s| s.parse::<usize>())?;
    if phrase_count > 100_000 || !(1..=200).contains(&rounds) || args.next().is_some() {
        return Err(
            "usage: typing_perf DICTIONARY [SYNTHETIC_PHRASES<=100000] [ROUNDS=1..200]".into(),
        );
    }
    let start = Instant::now();
    let mut engine = Engine::new(Dictionary::from_path(dict)?);
    let load_us = start.elapsed().as_micros();
    let mut phrases = Vec::with_capacity(phrase_count + 4);
    for i in 0..phrase_count {
        phrases.push(CustomPhrase::new(&code(i), &format!("synthetic {i}")));
    }
    if phrase_count != 0 {
        phrases.extend([
            CustomPhrase::new("eg", "e.g."),
            CustomPhrase::new("eg", "例"),
            CustomPhrase::new("nihao", "你好"),
            CustomPhrase::new("shurufa", "输入法"),
        ]);
    }
    let start = Instant::now();
    engine
        .set_custom_phrases(phrases)
        .map_err(std::io::Error::other)?;
    let phrases_load_us = start.elapsed().as_micros();
    let mut samples = Vec::with_capacity(rounds * 128);
    let mut misses = 0;
    let mut signature = DefaultHasher::new();
    for round in 0..=rounds {
        for input in INPUTS {
            engine.clear();
            let mut timings = Vec::with_capacity(input.len());
            let mut successful = 0;
            for key in input.chars() {
                let start = Instant::now();
                engine.push(key);
                let result = engine.query();
                let elapsed = start.elapsed().as_nanos();
                if round == 0 {
                    continue;
                }
                timings.push(elapsed);
                result.is_ok().hash(&mut signature);
                match result {
                    Ok(query) => {
                        successful += 1;
                        // 日期、时间等快捷项随时钟变化，不参与词库候选顺序对照。
                        let stable = query
                            .candidates
                            .items
                            .iter()
                            .filter(|c| c.kind != CandidateKind::Shortcut);
                        stable.clone().count().hash(&mut signature);
                        for c in stable.take(10) {
                            black_box(&c.text).hash(&mut signature);
                        }
                    }
                    Err(_) => misses += 1,
                }
            }
            if round > 0 {
                black_box(successful);
                samples.extend(timings);
            }
        }
    }
    samples.sort_unstable();
    println!(
        r#"{{"phrases":{phrase_count},"samples":{},"parse_errors":{misses},"load_us":{load_us},"phrases_load_us":{phrases_load_us},"p50_ns":{},"p95_ns":{},"p99_ns":{},"max_ns":{},"candidate_digest":"{:016x}"}}"#,
        samples.len(),
        percent(&samples, 50),
        percent(&samples, 95),
        percent(&samples, 99),
        samples.last().unwrap(),
        signature.finish(),
    );
    Ok(())
}
