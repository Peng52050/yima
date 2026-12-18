//! 逸码输入法内核。
//!
//! 平台无关：词库、拼音解析、候选生成、排序、学习与翻译的接口全部在这里。
//! 平台层（IMK / TSF / IBus-Fcitx）只负责把按键喂给 [`Engine`]、把候选画出来。
//! 判断标准：换掉 IMK 换成 TSF，不应该需要改这里的任何一行。

pub use yima_code as code;

pub mod calculation;
pub mod candidate;
pub mod chaizi;
pub mod code_scheme;
pub mod composition;
pub mod contacts;
pub mod correction;
pub mod custom_phrase;
pub mod email;
pub mod emoji;
pub mod engine;
pub mod english;
pub mod fuzzy;
pub mod history;
mod i18n;
pub mod japanese;
pub mod nine_key;
pub mod otp;
pub mod panel;
pub mod parser;
pub use parser::{MAX_TOLERANT_ALIAS_LEN, validate_tolerant_spelling_rules};
pub mod punctuation;
pub mod ranking;
pub mod root_chart;
pub mod sentence;
pub mod shortcut;
pub mod shuangpin;
pub mod spacing;
pub mod storage;
pub mod swipe;
pub mod traditional;
pub mod vietnamese;
pub mod voice;
pub mod zhuyin;

pub use custom_phrase::CustomPhrase;

pub use calculation::{CalculationCompletion, calculation_completions, may_end_calculation};
pub use candidate::{
    Candidate, CandidateKind, CandidateLayout, CandidateList, Cell, GRID_ROWS, Grid,
    LEARNING_LANGUAGE_OFF, Language, MAX_CELL_EMS, PartOfSpeech, Sense, Translation, blockable,
    differs_from_lead, learning_languages,
};
pub use code_scheme::{
    BUILTIN_DING_PRESETS, CodeInputMode, CodeScheme, DingCategory, DingPreset, DingRule,
    EmptyCodeAction,
};
pub use composition::Composition;
pub use contacts::{Contact, ContactBook};
pub use correction::{
    Correction, DEFAULT_RIME_SUPER_ABBREV_RULES, MAX_EXPANDED_SPELLING_RULES, RimeDerivations,
    RimeRuleError, RimeRuleIssue, RimeRuleWarning, SpellingRule, SuperAbbrevProfile,
    compile_rime_derivations, compile_rime_super_abbrev, compile_rime_tolerant_derivations,
    validate_spelling_rules,
};
pub use email::{EmailCompletion, email_completions};
pub use emoji::{EmojiTable, skin_tone_variants};
pub use engine::CodeWordUndo;
pub use engine::{
    AnnotationReport, AppProfile, AutoWordMode, AuxCodeMode, AuxSegment, BOOKS, Backspace, Book,
    CandidateOrigin, CharTable, ChoiceModel, ChoiceNote, ChoiceProfile, ChoiceScore, ChoiceTier,
    CloudWord, CommitEntry, DEFAULT_AUX_CODE_KEY, DEFAULT_AUX_GATHER_KEY, DelimiterSingleCharMode,
    ENGLISH_CANDIDATES_MAX, Encounter, Engine, EngineSession, ExplicitWordError, FRESH_UNTIL,
    FilledGloss, Forgotten, GlossFiller, INPUT_LOG_VERSION, ImportPreview, InputLogEntry,
    InputLogger, InputPrivacy, InputSource, Learner, LevelCount, MadeWord, MarkedKind, MarkedSegment, ModeKeys,
    NEURAL_MARGIN, NEURAL_WEIGHT, NoGlossFiller, NoInputLogger, NoLearner, NoPredictor,
    NoTranslator, NoUsageMeter, NoVocabularyTracker, Prediction, PredictionKind, PredictionPolicy,
    PredictionRequest, Predictor, PreparedSymbolGuide, QUESTION_PREFIX, Query,
    RESCORE_CONTEXT_CHARS, RawPreedit, ReverseCategory, ReverseSettings, ReverseTable,
    SYMBOLS_BIN_FILE, SEMICOLON_PHRASE_FILE, SYMBOLS_SHARED_DIR, SemicolonSplitPreview,
    SemicolonStatus, SequenceAction, SharedPunctuationWatcher,
    SharedSymbolRecompiler, ShortcodeColumns, ShortcodeStamp, ShortcodeTable,
    ShortcodeUndoGeneration, SurroundingText, SymbolFileIssue, SymbolFileIssueKind,
    SymbolFileSnapshot, SymbolGuideStatus, TIPS_BIN_FILE, Timings, TipsTable, Translator,
    USE_SYMBOLS_BIN_FILE, Usage,
    UsageMeter, UsageSummary, UserWordCodeRule, VocabularySummary, VocabularyTracker, Wake,
    append_user_word_yaml, book_scale, clear_semicolon_phrases, compile_reverse_to_bin,
    compile_symbols_to_bin, compile_tips_to_bin, export_words_with_codes, import_scheme_symbols,
    import_semicolon_phrases, import_shared_symbols, is_user_words_yaml_name,
    is_valid_aux_code_key, load_or_compile_reverse, load_user_code_words_yaml,
    migrate_legacy_scheme_files, remove_user_code_word_yaml, remove_user_word_yaml,
    restore_semicolon_phrases, restore_symbols_backup, scheme_from_user_words_yaml_name,
    scheme_symbol_directory,
    semicolon_file_snapshot, semicolon_status, split_semicolon_and_shortcodes, symbol_file_issues,
    symbol_file_snapshot, symbol_files_for_scheme, symbol_guide_status, symbol_shortcut_conflicts,
    user_words_yaml_path,
};
pub use fuzzy::{CustomRule, FuzzyRules};
pub use history::{DEFAULT_FRESH_SECONDS, InputHistory};
pub use japanese::RomajiComposer;
pub use panel::{
    NoPanelHistory, PANEL_COLUMNS, PanelGroup, PanelHistory, PanelSection, PanelUse, SymbolPanel,
    catalog_sections, common_items,
};
pub use parser::{ParseError, Segmentation};
pub use punctuation::{CustomPair, PRESET_PAIRS, PairEdit, Punctuation};
pub use shuangpin::{Layout as ShuangpinLayout, Scheme as ShuangpinScheme};
pub use swipe::{CornerDecoder, ShapeDecoder, SwipeDecoder, SwipeKey, SwipeLexicon, SwipePoint};
pub use traditional::{Traditional, TraditionalVariant};
pub use vietnamese::{
    TelexComposer, complete as complete_vietnamese, suggest as suggest_vietnamese,
};
pub use voice::{NoTranscriber, Transcriber, TranscriptEvent};
pub use yima_dictionary as dictionary;
