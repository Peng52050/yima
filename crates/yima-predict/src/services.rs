//! 按独立授权构建联想、翻译与释义服务。关闭某项不隐式启用另一项。

use std::path::PathBuf;

use yima_core::{Engine, GlossFiller, NoGlossFiller, NoPredictor, Predictor};

use crate::{CloudGlossFiller, CloudPredictor, PredictConfig};

pub struct CloudServices {
    predictor: Box<dyn Predictor>,
    translator: Box<dyn Predictor>,
    filler: Box<dyn GlossFiller>,
}

impl CloudServices {
    pub fn load(config: &PredictConfig, usage: Option<PathBuf>) -> Self {
        let mut services = Self {
            predictor: Box::new(NoPredictor),
            translator: Box::new(NoPredictor),
            filler: Box::new(NoGlossFiller),
        };
        if config.prediction_allowed() {
            match CloudPredictor::new_with_usage(config, usage.clone()) {
                Ok(provider) => services.predictor = Box::new(provider),
                Err(error) => tracing::warn!(%error, "Cloud prediction unavailable"),
            }
        }
        if config.translation_allowed() {
            match CloudPredictor::new_with_usage(config, usage.clone()) {
                Ok(provider) => services.translator = Box::new(provider),
                Err(error) => tracing::warn!(%error, "Cloud translation unavailable"),
            }
            if config.vocabulary_translation {
                match CloudGlossFiller::new_with_usage(config, usage) {
                    Ok(provider) => services.filler = Box::new(provider),
                    Err(error) => tracing::warn!(%error, "Cloud glossary unavailable"),
                }
            }
        }
        services
    }

    pub fn install(self, engine: &mut Engine) {
        engine.set_predictor(self.predictor);
        // 使用显式空提供方，避免仅为兼容其他调用方而保留的联想器回退。
        engine.set_translation_predictor(Some(self.translator));
        engine.set_gloss_filler(self.filler);
    }
}
