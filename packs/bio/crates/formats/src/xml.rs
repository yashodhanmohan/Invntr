//! A small XML reader for the SnapGene packets: elements and their attributes. Text between tags
//! is ignored (the packets we read keep everything in attributes). No DTD, no external
//! entities: only the five predefined entities and numeric character references are decoded, so
//! there is nothing to expand. Nesting depth and element count are capped.

/// Deepest element nesting accepted
pub(crate) const MAX_DEPTH: usize = 64;
/// Most elements accepted in one document
pub(crate) const MAX_ELEMENTS: usize = 250_000;
/// Most attributes accepted on one element
const MAX_ATTRS: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
}

impl Element {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
}

/// The root element of `text`. The prolog, comments and processing instructions are skipped.
pub(crate) fn parse(text: &str) -> Result<Element, String> {
    let b = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut count = 0usize;
    while let Some(lt) = find(b, i, b"<") {
        i = lt;
        if b.get(i..).is_some_and(|r| r.starts_with(b"<?")) {
            i = skip_past(b, i, b"?>", "a processing instruction")?;
        } else if b.get(i..).is_some_and(|r| r.starts_with(b"<!--")) {
            i = skip_past(b, i.saturating_add(4), b"-->", "a comment")?;
        } else if b.get(i..).is_some_and(|r| r.starts_with(b"<![CDATA[")) {
            i = skip_past(b, i.saturating_add(9), b"]]>", "a CDATA section")?;
        } else if b.get(i..).is_some_and(|r| r.starts_with(b"<!")) {
            return Err("a DTD or declaration is not supported".into());
        } else if b.get(i..).is_some_and(|r| r.starts_with(b"</")) {
            let end = find(b, i, b">").ok_or("an end tag is not closed")?;
            let name = slice(text, i.saturating_add(2), end)?.trim();
            let el = stack.pop().ok_or("an end tag without a start tag")?;
            if el.name != name {
                return Err(format!("<{}> is closed by </{name}>", el.name));
            }
            attach(el, &mut stack, &mut root)?;
            i = end.saturating_add(1);
        } else {
            let (el, next, self_closing) = start_tag(text, i)?;
            count = count.saturating_add(1);
            if count > MAX_ELEMENTS {
                return Err(format!("more than {MAX_ELEMENTS} elements"));
            }
            i = next;
            if self_closing {
                attach(el, &mut stack, &mut root)?;
            } else {
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("elements nested deeper than {MAX_DEPTH}"));
                }
                if root.is_some() && stack.is_empty() {
                    return Err("more than one root element".into());
                }
                stack.push(el);
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("<{}> is never closed", open.name));
    }
    root.ok_or_else(|| "no element".to_string())
}

fn attach(el: Element, stack: &mut [Element], root: &mut Option<Element>) -> Result<(), String> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(el),
        None if root.is_none() => *root = Some(el),
        None => return Err("more than one root element".into()),
    }
    Ok(())
}

fn find(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let hay = b.get(from..)?;
    if needle.len() == 1 {
        return hay.iter().position(|&c| Some(&c) == needle.first()).map(|p| p.saturating_add(from));
    }
    hay.windows(needle.len()).position(|w| w == needle).map(|p| p.saturating_add(from))
}

fn skip_past(b: &[u8], from: usize, end: &[u8], what: &str) -> Result<usize, String> {
    find(b, from, end).map(|p| p.saturating_add(end.len())).ok_or_else(|| format!("{what} is not closed"))
}

fn slice(text: &str, a: usize, b: usize) -> Result<&str, String> {
    text.get(a..b).ok_or_else(|| "invalid text position".to_string())
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_space(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|&c| is_space(c)) {
        i = i.saturating_add(1);
    }
    i
}

/// `<name a="1" b='2'>` or `<name/>` starting at `at` (which is the `<`). Returns the element,
/// the index after the tag and whether it closes itself.
fn start_tag(text: &str, at: usize) -> Result<(Element, usize, bool), String> {
    let b = text.as_bytes();
    let name_start = at.saturating_add(1);
    let mut i = name_start;
    while b.get(i).is_some_and(|&c| !is_space(c) && c != b'/' && c != b'>') {
        i = i.saturating_add(1);
    }
    let name = slice(text, name_start, i)?;
    if name.is_empty() {
        return Err("a tag without a name".into());
    }
    let mut el = Element { name: name.to_string(), ..Element::default() };
    loop {
        i = skip_space(b, i);
        match b.get(i) {
            None => return Err(format!("<{name}> is not closed")),
            Some(b'>') => return Ok((el, i.saturating_add(1), false)),
            Some(b'/') => {
                return if b.get(i.saturating_add(1)) == Some(&b'>') { Ok((el, i.saturating_add(2), true)) } else { Err(format!("stray '/' in <{name}>")) };
            }
            Some(_) => {}
        }
        let key_start = i;
        while b.get(i).is_some_and(|&c| !is_space(c) && !matches!(c, b'=' | b'>' | b'/')) {
            i = i.saturating_add(1);
        }
        let key = slice(text, key_start, i)?;
        i = skip_space(b, i);
        if b.get(i) != Some(&b'=') {
            return Err(format!("attribute {key:?} of <{name}> has no value"));
        }
        i = skip_space(b, i.saturating_add(1));
        let quote = match b.get(i) {
            Some(&q) if q == b'"' || q == b'\'' => q,
            _ => return Err(format!("attribute {key:?} of <{name}> is not quoted")),
        };
        let value_start = i.saturating_add(1);
        let close = find(b, value_start, &[quote]).ok_or_else(|| format!("attribute {key:?} of <{name}> is not closed"))?;
        if el.attrs.len() >= MAX_ATTRS {
            return Err(format!("<{name}> has more than {MAX_ATTRS} attributes"));
        }
        if el.attrs.iter().any(|(k, _)| k == key) {
            return Err(format!("attribute {key:?} of <{name}> appears twice"));
        }
        el.attrs.push((key.to_string(), decode_entities(slice(text, value_start, close)?)));
        i = close.saturating_add(1);
    }
}

/// Replace `&lt; &gt; &amp; &quot; &apos; &nbsp;` and `&#10;` / `&#x0A;` by what they stand for.
/// Anything else after an `&` is kept as written.
pub(crate) fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        let decoded = tail.bytes().take(11).position(|c| c == b';').and_then(|semi| entity(tail.get(1..semi)?).map(|c| (c, semi)));
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = tail.get(semi.saturating_add(1)..).unwrap_or_default();
            }
            None => {
                out.push('&');
                rest = tail.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse::<u32>().ok()?,
            };
            Some(char::from_u32(code).unwrap_or('\u{FFFD}'))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_and_attributes() {
        let root = parse("<?xml version=\"1.0\"?><!-- c --><A x='1' y=\"a&amp;b\"><B/><B z=\"&#10;&#x41;\"></B>text<C>t</C></A>\n").unwrap();
        assert_eq!(root.name, "A");
        assert_eq!(root.attr("x"), Some("1"));
        assert_eq!(root.attr("y"), Some("a&b"));
        assert_eq!(root.children.len(), 3);
        assert_eq!(root.children_named("B").count(), 2);
        assert_eq!(root.children[1].attr("z"), Some("\nA"));
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        for bad in ["", "<a>", "<a></b>", "<a b=1/>", "<a b/>", "<a/><b/>", "<!DOCTYPE a><a/>", "<a b=\"1\" b=\"2\"/>", "</a>", "<>", "<a", "<a b=\"x"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn nesting_and_size_are_capped() {
        let deep = format!("{}{}", "<a>".repeat(MAX_DEPTH + 1), "</a>".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep).is_err());
        let ok = format!("{}{}", "<a>".repeat(MAX_DEPTH), "</a>".repeat(MAX_DEPTH));
        assert!(parse(&ok).is_ok());
        let wide = format!("<r>{}</r>", "<a/>".repeat(MAX_ELEMENTS));
        assert!(parse(&wide).is_err());
    }

    #[test]
    fn entities() {
        assert_eq!(decode_entities("a &lt;b&gt; &amp;amp; &quot;&apos; &#65;&#x42; &nbsp;"), "a <b> &amp; \"' AB  ");
        assert_eq!(decode_entities("&unknown; & &#; &#xZZ; &#99999999999; &"), "&unknown; & &#; &#xZZ; &#99999999999; &");
        assert_eq!(decode_entities("&#xD800;"), "\u{FFFD}");
        assert_eq!(decode_entities("café &amp; ®"), "café & ®");
    }
}
