//! The words Rune shows: one file per language in assets/lang, read when it is chosen; English is built in and fills any gap.
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

pub struct Lang { pub code: &'static str, /** As its speakers write it. */ pub name: &'static str, pub english: &'static str, pub rtl: bool }
const fn l(code: &'static str, name: &'static str, english: &'static str, rtl: bool) -> Lang { Lang { code, name, english, rtl } }
/// Every language, in the order they are offered.
pub static LANGUAGES: [Lang; 75] = [
    l("ar", "العربية", "Arabic", true), l("en", "English", "English", false), l("af", "Afrikaans", "Afrikaans", false), l("sq", "Shqip", "Albanian", false), l("am", "አማርኛ", "Amharic", false),
    l("hy", "Հայերեն", "Armenian", false), l("az", "Azərbaycanca", "Azerbaijani", false), l("eu", "Euskara", "Basque", false), l("be", "Беларуская", "Belarusian", false),
    l("bn", "বাংলা", "Bengali", false), l("bg", "Български", "Bulgarian", false), l("my", "မြန်မာ", "Burmese", false), l("ca", "Català", "Catalan", false),
    l("hr", "Hrvatski", "Croatian", false), l("cs", "Čeština", "Czech", false), l("da", "Dansk", "Danish", false), l("nl", "Nederlands", "Dutch", false), l("et", "Eesti", "Estonian", false),
    l("fil", "Filipino", "Filipino", false), l("fi", "Suomi", "Finnish", false), l("fr", "Français", "French", false), l("gl", "Galego", "Galician", false),
    l("ka", "ქართული", "Georgian", false), l("de", "Deutsch", "German", false), l("el", "Ελληνικά", "Greek", false), l("gu", "ગુજરાતી", "Gujarati", false), l("ha", "Hausa", "Hausa", false),
    l("hi", "हिन्दी", "Hindi", false), l("hu", "Magyar", "Hungarian", false), l("is", "Íslenska", "Icelandic", false),
    l("id", "Bahasa Indonesia", "Indonesian", false), l("ga", "Gaeilge", "Irish", false), l("it", "Italiano", "Italian", false), l("ja", "日本語", "Japanese", false),
    l("kn", "ಕನ್ನಡ", "Kannada", false), l("kk", "Қазақша", "Kazakh", false), l("km", "ខ្មែរ", "Khmer", false), l("ko", "한국어", "Korean", false),
    l("ckb", "کوردیی ناوەندی", "Kurdish (Sorani)", true), l("ky", "Кыргызча", "Kyrgyz", false), l("lo", "ລາວ", "Lao", false), l("lv", "Latviešu", "Latvian", false),
    l("lt", "Lietuvių", "Lithuanian", false), l("mk", "Македонски", "Macedonian", false), l("ms", "Bahasa Melayu", "Malay", false), l("ml", "മലയാളം", "Malayalam", false),
    l("mr", "मराठी", "Marathi", false), l("mn", "Монгол", "Mongolian", false), l("ne", "नेपाली", "Nepali", false), l("nb", "Norsk", "Norwegian", false),
    l("pl", "Polski", "Polish", false), l("pt-BR", "Português (Brasil)", "Portuguese (Brazil)", false), l("pt-PT", "Português (Portugal)", "Portuguese (Portugal)", false),
    l("pa", "ਪੰਜਾਬੀ", "Punjabi", false), l("ro", "Română", "Romanian", false), l("ru", "Русский", "Russian", false), l("sr", "Srpski", "Serbian", false),
    l("zh-Hans", "简体中文", "Simplified Chinese", false), l("si", "සිංහල", "Sinhala", false), l("sk", "Slovenčina", "Slovak", false), l("sl", "Slovenščina", "Slovenian", false),
    l("so", "Soomaali", "Somali", false), l("es", "Español", "Spanish", false), l("sw", "Kiswahili", "Swahili", false), l("sv", "Svenska", "Swedish", false), l("tg", "Тоҷикӣ", "Tajik", false),
    l("ta", "தமிழ்", "Tamil", false), l("te", "తెలుగు", "Telugu", false), l("th", "ไทย", "Thai", false), l("zh-Hant", "繁體中文", "Traditional Chinese", false),
    l("tr", "Türkçe", "Turkish", false), l("uk", "Українська", "Ukrainian", false), l("ur", "اردو", "Urdu", true), l("uz", "Oʻzbekcha", "Uzbek", false),
    l("vi", "Tiếng Việt", "Vietnamese", false),
];
const EN: usize = 1;

type Words = HashMap<String, String>;
static ENGLISH: LazyLock<Words> = LazyLock::new(|| serde_json::from_str(include_str!("../../../assets/lang/en.json")).expect("the language file built into the program"));
/// None: English itself, or a language whose file is not there.
static CURRENT: RwLock<(usize, Option<Words>)> = RwLock::new((EN, None));
fn load(l: &Lang) -> Option<Words> {
    let p = crate::paths::asset(&format!("lang/{}.json", l.code));
    std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())).inspect_err(|e| crate::warn!("words: {}: {e}", p.display())).ok()
}

pub fn find(code: &str) -> Option<usize> { LANGUAGES.iter().position(|l| l.code.eq_ignore_ascii_case(code)) }

/// The language Windows shows, when Rune speaks it ("zh-CN" is zh-Hans, "es-MX" es), else English.
pub fn for_locale(locale: &str) -> &'static str {
    if let Some(i) = find(locale) { return LANGUAGES[i].code; }
    let l = locale.to_ascii_lowercase();
    let base = match l.split('-').next().unwrap_or("") {
        "zh" if l.contains("hant") || l.ends_with("tw") || l.ends_with("hk") || l.ends_with("mo") => "zh-Hant",
        "zh" => "zh-Hans",
        "pt" if l == "pt" || l.ends_with("-br") => "pt-BR",
        "pt" => "pt-PT",
        // Other names of the same, and the nearest of what is there.
        "no" | "nn" => "nb", "in" => "id", "tl" => "fil", "ku" => "ckb", "bs" => "hr", "mo" => "ro",
        base => base,
    };
    LANGUAGES.iter().find(|x| x.code == base).map_or("en", |x| x.code)
}
/// The name Windows knows the language by, where a bare one means something else to it (Arabic alone has Saudi Arabia's calendar).
pub fn windows_locale() -> &'static str { match language() { "ar" => "ar-EG", "zh-Hans" => "zh-CN", "zh-Hant" => "zh-TW", "sr" => "sr-Latn-RS", "ckb" => "ku-Arab-IQ", "nb" => "nb-NO", l => l } }
pub fn set_language(code: &str) {
    let i = find(code).unwrap_or(EN);
    let mut c = CURRENT.write().unwrap();
    if c.0 != i { *c = (i, if i == EN { None } else { load(&LANGUAGES[i]) }); }
}
pub fn language() -> &'static str { LANGUAGES[CURRENT.read().unwrap().0].code }
/// Written right to left: the window, the toasts and the tray menu are mirrored.
pub fn rtl() -> bool { LANGUAGES[CURRENT.read().unwrap().0].rtl }

/// A key's words (the key itself when no language has it).
pub fn t(key: &str) -> String {
    CURRENT.read().unwrap().1.as_ref().and_then(|w| w.get(key)).or_else(|| ENGLISH.get(key)).cloned().unwrap_or_else(|| key.to_string())
}
/// A key's words with {0}, {1}... filled in.
pub fn tf(key: &str, args: &[&str]) -> String {
    let mut s = t(key);
    for (i, a) in args.iter().enumerate() { s = s.replace(&format!("{{{i}}}"), a); }
    s
}
/// A number with its word in the right form, from "{key}.one/two/few/many/other".
pub fn count(key: &str, n: u64) -> String {
    let full = format!("{key}.{}", plural(language(), n));
    let has = match &CURRENT.read().unwrap().1 { Some(w) => w, None => &*ENGLISH }.contains_key(&full);
    tf(&if has { full } else { format!("{key}.other") }, &[&n.to_string()])
}
pub fn plural(language: &str, n: u64) -> &'static str {
    let (ten, hundred) = (n % 10, n % 100);
    let teen = (11..=14).contains(&hundred);
    match language {
        "ar" => match n { 1 => "one", 2 => "two", _ => match hundred { 3..=10 => "few", 11..=99 => "many", _ => "other" } },
        "zh-Hans" | "zh-Hant" | "ja" | "ko" | "th" | "vi" | "id" | "ms" | "km" | "lo" | "my" => "other",
        "ru" | "uk" | "be" => match ten { 1 if hundred != 11 => "one", 2..=4 if !teen => "few", _ => "many" },
        "pl" => match ten { _ if n == 1 => "one", 2..=4 if !teen => "few", _ => "many" },
        "sr" | "hr" => match ten { 1 if hundred != 11 => "one", 2..=4 if !teen => "few", _ => "other" },
        "cs" | "sk" => match n { 1 => "one", 2..=4 => "few", _ => "other" },
        "sl" => match hundred { 1 => "one", 2 => "two", 3 | 4 => "few", _ => "other" },
        "lt" => match ten { _ if (11..=19).contains(&hundred) => "other", 1 => "one", 2..=9 => "few", _ => "other" },
        "lv" => match ten { _ if (11..=19).contains(&hundred) => "zero", 0 => "zero", 1 => "one", _ => "other" },
        "ro" => match n { 1 => "one", 0 => "few", _ if (1..=19).contains(&hundred) => "few", _ => "other" },
        "ga" => match n { 1 => "one", 2 => "two", 3..=6 => "few", 7..=10 => "many", _ => "other" },
        "is" | "mk" => if ten == 1 && hundred != 11 { "one" } else { "other" },
        "fil" => if n <= 3 && n > 0 || !matches!(ten, 4 | 6 | 9) { "one" } else { "other" },
        "pt-BR" | "fr" | "hy" | "hi" | "bn" | "gu" | "kn" | "am" | "pa" | "si" => if n <= 1 { "one" } else { "other" },
        _ => if n == 1 { "one" } else { "other" },
    }
}
/// Keeps a left-to-right run (like "2560×1440") in order inside Arabic text.
pub fn ltr(s: &str) -> String { if rtl() { format!("\u{2066}\u{200E}{s}\u{200E}\u{2069}") } else { s.to_string() } }
/// "5:00", or "1:02:05" from an hour on.
pub fn duration(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    /// Every key of the English, no other, with the same places for numbers and names.
    fn every_language_is_whole() {
        let places = |s: &str| { let mut v: Vec<char> = s.match_indices('{').filter_map(|(i, _)| s[i + 1..].chars().next()).collect(); v.sort(); v };
        // Forms by number differ between languages; one that lacks its own takes the last.
        let counted = |k: &str| [".one", ".two", ".few", ".many", ".other", ".zero"].iter().any(|e| k.ends_with(e));
        for l in &LANGUAGES {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/lang").join(format!("{}.json", l.code));
            let w: Words = serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", l.code))).unwrap_or_else(|e| panic!("{}: {e}", l.code));
            for (k, e) in ENGLISH.iter().filter(|k| !counted(k.0)) {
                let t = w.get(k).unwrap_or_else(|| panic!("{}: no {k}", l.code));
                assert!(!t.is_empty() && places(t) == places(e), "{}: {k}: {t}", l.code);
            }
            for k in w.keys().filter(|k| !counted(k)) { assert!(ENGLISH.contains_key(k), "{}: {k} is nowhere used", l.code); }
            let bases: std::collections::HashSet<&str> = ENGLISH.keys().filter(|k| k.starts_with("count.")).filter_map(|k| k.rsplit_once('.')).map(|k| k.0).collect();
            for b in bases { for n in 0..=200 { let k = format!("{b}.{}", plural(l.code, n)); assert!(w.contains_key(&k), "{}: no {k}", l.code); } }
        }
    }
    #[test]
    fn languages_by_windows_names() {
        for (locale, code) in [("es-MX", "es"), ("zh-TW", "zh-Hant"), ("zh-CN", "zh-Hans"), ("ar-KW", "ar"), ("pt-PT", "pt-PT"), ("pt-BR", "pt-BR"), ("nn-NO", "nb"), ("sr-Latn-RS", "sr"), ("ku-Arab-IQ", "ckb"), ("fil-PH", "fil"), ("xx-YY", "en")] { assert_eq!(for_locale(locale), code, "{locale}"); }
        assert_eq!((plural("ar", 11), plural("ru", 22), plural("pl", 21), plural("cs", 5), plural("lv", 10), plural("sl", 102)), ("many", "few", "many", "other", "zero", "two"));
        assert_eq!(duration(3725), "1:02:05");
    }
}
