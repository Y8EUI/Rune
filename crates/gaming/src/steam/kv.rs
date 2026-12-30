//! Steam's KeyValues: the binary files under appcache\stats, and the text ones (.vdf, .acf).

pub enum Value<'a> { Node(Node<'a>), Text(&'a [u8]), Number(f64) }
/// Entries in the file's order; keys are looked up in any case.
#[derive(Default)]
pub struct Node<'a>(pub Vec<(&'a [u8], Value<'a>)>);

impl<'a> Node<'a> {
    pub fn get(&self, key: &str) -> Option<&Value<'a>> { self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(key.as_bytes())).map(|(_, v)| v) }
    pub fn node(&self, key: &str) -> Option<&Node<'a>> { match self.get(key) { Some(Value::Node(n)) => Some(n), _ => None } }
    pub fn text(&self, key: &str) -> Option<String> {
        match self.get(key)? { Value::Text(t) => Some(String::from_utf8_lossy(t).into_owned()), Value::Number(n) => Some(n.to_string()), Value::Node(_) => None }
    }
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key)? { Value::Number(n) => Some(*n), Value::Text(t) => std::str::from_utf8(t).ok()?.trim().parse().ok(), Value::Node(_) => None }
    }
    /// The entries that are nodes with a number for a name.
    pub fn numbered(&self) -> impl Iterator<Item = (u32, &Node<'a>)> {
        self.0.iter().filter_map(|(k, v)| match v { Value::Node(n) => Some((std::str::from_utf8(k).ok()?.parse().ok()?, n)), _ => None })
    }
}

/// A whole binary file; None when it is cut short or holds a type these files never do.
pub fn parse(b: &[u8]) -> Option<Node<'_>> { node(b, &mut 0, 0).filter(|n| !n.0.is_empty()) }

fn node<'a>(b: &'a [u8], at: &mut usize, depth: u32) -> Option<Node<'a>> {
    let mut n = Node::default();
    loop {
        // The outermost entries may end with the file.
        let Some(kind) = b.get(*at) else { return (depth == 0).then_some(n) };
        *at += 1;
        if matches!(kind, 8 | 11) { return Some(n); }
        let key = zero(b, at)?;
        let value = match kind {
            0 if depth < 32 => Value::Node(node(b, at, depth + 1)?),
            1 => Value::Text(zero(b, at)?),
            2 => Value::Number(i32::from_le_bytes(fixed(b, at)?) as f64),
            3 => Value::Number(f32::from_le_bytes(fixed(b, at)?) as f64),
            7 => Value::Number(u64::from_le_bytes(fixed(b, at)?) as f64),
            10 => Value::Number(i64::from_le_bytes(fixed(b, at)?) as f64),
            _ => return None,
        };
        n.0.push((key, value));
    }
}
pub fn zero<'a>(b: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let rest = b.get(*at..)?;
    let end = rest.iter().position(|c| *c == 0)?;
    *at += end + 1;
    Some(&rest[..end])
}
fn fixed<const N: usize>(b: &[u8], at: &mut usize) -> Option<[u8; N]> {
    let v = b.get(*at..*at + N)?.try_into().ok()?;
    *at += N;
    Some(v)
}

/// The values of every `"key" "value"` pair with this key in a text file, wherever it is nested, as written.
pub fn fields<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    let mut parts = text.split('"').skip(1);
    // Split at the quotes: a token, what is between, a token... A value with an escaped quote is not one these keys have.
    std::iter::from_fn(move || loop {
        let token = parts.next()?;
        let between = parts.next()?;
        if token.eq_ignore_ascii_case(key) && !between.is_empty() && between.chars().all(char::is_whitespace) {
            let value = parts.next()?;
            parts.next();
            return Some(value);
        }
    })
}

/// When each app was last played (Unix seconds), from a localconfig.vdf: each "LastPlayed" directly in an app's block under "apps".
pub fn last_played(vdf: &str) -> std::collections::HashMap<u32, i64> {
    let (mut played, mut path, mut key): (_, Vec<String>, Option<String>) = (std::collections::HashMap::new(), vec![], None);
    let mut c = vdf.chars().peekable();
    while let Some(ch) = c.next() {
        match ch {
            '"' => {
                let mut token = String::new();
                while let Some(x) = c.next() {
                    match x { '"' => break, '\\' => token.extend(c.next()), _ => token.push(x) }
                }
                let Some(k) = key.take() else { key = Some(token); continue };
                if let [.., apps, app] = path.as_slice() && k.eq_ignore_ascii_case("LastPlayed") && apps.eq_ignore_ascii_case("apps")
                    && let (Ok(app), Ok(when)) = (app.parse(), token.parse()) { played.insert(app, when); }
            }
            '{' => path.push(key.take().unwrap_or_default()),
            '}' => { path.pop(); key = None; }
            '/' if c.peek() == Some(&'/') => { c.by_ref().find(|x| *x == '\n'); }
            _ => {}
        }
    }
    played
}

/// Writes binary KeyValues for the tests.
#[cfg(test)]
pub struct Maker(pub Vec<u8>);
#[cfg(test)]
impl Maker {
    fn head(&mut self, kind: u8, name: &str) { self.0.push(kind); self.0.extend(name.as_bytes()); self.0.push(0); }
    pub fn node(&mut self, name: &str, inside: impl FnOnce(&mut Maker)) -> &mut Self { self.head(0, name); inside(self); self.0.push(8); self }
    pub fn text(&mut self, name: &str, v: &str) -> &mut Self { self.head(1, name); self.0.extend(v.as_bytes()); self.0.push(0); self }
    pub fn int(&mut self, name: &str, v: i32) -> &mut Self { self.head(2, name); self.0.extend(v.to_le_bytes()); self }
    pub fn float(&mut self, name: &str, v: f32) -> &mut Self { self.head(3, name); self.0.extend(v.to_le_bytes()); self }
    pub fn done(mut self) -> Vec<u8> { self.0.push(8); self.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_files_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(fields(vdf, "path").collect::<Vec<_>>(), [r"C:\\Program Files (x86)\\Steam", r"D:\\SteamLibrary"]);
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"367520\"\n\t\"name\"\t\t\"Hollow Knight\"\n\t\"installdir\"\t\t\"Hollow Knight\"\n}";
        assert_eq!((fields(acf, "appid").next(), fields(acf, "NAME").next(), fields(acf, "none").next()), (Some("367520"), Some("Hollow Knight"), None));
        let played = last_played(r#""Store" { "Steam" { "apps" // a note
            { "10" { "cloud" { "last" "x \" y" } "LastPlayed" "100" } "20" { "LastPlayed" "300" "Playtime" "5" } } } "friends" { "LastPlayed" "999" } }"#);
        assert_eq!((played.len(), played[&10], played[&20]), (2, 100, 300));
        assert!(last_played("}}}{\"").is_empty());
    }
}
