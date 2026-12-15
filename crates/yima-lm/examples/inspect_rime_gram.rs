//! 与上游对拍时打印完整键的原始整数；从不启用该模型的线上评分。

use std::env;
use std::path::Path;

use yima_lm::OctagramModel;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: inspect_rime_gram <model.gram> [key...]")?;
    let model = OctagramModel::open(Path::new(&path))?;
    for key in args {
        match model.lookup_rime_raw(&key) {
            Some(raw) => println!("{key}\t{raw}"),
            None => println!("{key}\t-"),
        }
    }
    Ok(())
}
