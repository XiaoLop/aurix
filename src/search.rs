use pinyin::ToPinyin;

pub mod features;
pub mod ranking;

pub fn pinyin_forms(name: &str) -> Option<(String, String)> {
    let mut full = String::new();
    let mut initials = String::new();
    let mut has_pinyin = false;
    for character in name.chars() {
        if let Some(pinyin) = character.to_pinyin() {
            has_pinyin = true;
            full.push_str(pinyin.plain());
            initials.push_str(pinyin.first_letter());
        } else if character.is_ascii_alphanumeric() {
            let character = character.to_ascii_lowercase();
            full.push(character);
            initials.push(character);
        }
    }
    has_pinyin.then_some((full, initials))
}
