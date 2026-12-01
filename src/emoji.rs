// every emoji Windows knows, by its Unicode name

use std::sync::OnceLock;
use windows::core::PCSTR;
use windows::Win32::Globalization::*;

const shown: usize = 70;

pub struct Emoji {
    pub text: String,
    pub name: String,
}

// what people call some of the popular ones. These come first
const nicknames: [(u32, &str); 16] = [
    (0x2764, "red heart love"),
    (0x1F602, "laughing crying lol face"),
    (0x1F62D, "crying sob face"),
    (0x1F44D, "thumbs up yes"),
    (0x1F44E, "thumbs down no"),
    (0x1F64F, "pray please thanks"),
    (0x1F525, "fire lit"),
    (0x1F480, "skull dead"),
    (0x1F389, "party tada"),
    (0x1F60A, "smiling happy face"),
    (0x1F60D, "heart eyes love face"),
    (0x1F923, "rofl laughing face"),
    (0x1F914, "thinking hmm face"),
    (0x1F440, "eyes looking"),
    (0x2705, "check mark done yes"),
    (0x274C, "cross no wrong"),
];

fn official(c: u32) -> Option<String> {
    let mut buf = [0u8; 128];
    let mut err = UErrorCode(0);
    let p = PCSTR(buf.as_mut_ptr());
    let n = unsafe { u_charName(c as i32, U_UNICODE_CHAR_NAME, p, buf.len() as i32, &mut err) };
    let name = buf.get(..usize::try_from(n).ok()?)?;
    (n > 0).then(|| String::from_utf8_lossy(name).to_lowercase())
}

fn has(c: u32, what: UProperty) -> bool {
    unsafe { u_hasBinaryProperty(c as i32, what) != 0 }
}

fn emoji(c: u32, name: String) -> Option<Emoji> {
    let mut text = char::from_u32(c)?.to_string();
    if !has(c, UCHAR_EMOJI_PRESENTATION) {
        // asks for the colored one
        text.push('\u{FE0F}');
    }
    Some(Emoji { text, name })
}

pub fn all() -> &'static [Emoji] {
    static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();
    ALL.get_or_init(|| {
        let named = nicknames.iter().filter_map(|&(c, name)| emoji(c, name.into()));
        let rest = (0x2000..0x1FB00).filter(|&c| {
            has(c, UCHAR_EMOJI)
                // skin colors and parts of flags
                && !has(c, UCHAR_EMOJI_COMPONENT)
                && nicknames.iter().all(|n| n.0 != c)
        });
        named.chain(rest.filter_map(|c| emoji(c, official(c)?))).collect()
    })
}

pub fn search(query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<usize> = (0..all().len()).filter(|&i| all()[i].name.contains(&q)).collect();
    hits.sort_by_key(|&i| !all()[i].name.split(' ').any(|w| w.starts_with(&q)));
    hits.truncate(shown);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str) -> &'static str {
        &all()[search(query)[0]].text
    }

    #[test]
    fn finds_emoji_by_name() {
        assert!(all().len() > 1000);
        assert_eq!(first("heart"), "\u{2764}\u{FE0F}");
        assert_eq!(first("lol"), "\u{1F602}");
        assert_eq!(first("rocket"), "\u{1F680}");
        assert!(search("no such emoji").is_empty());
    }
}
