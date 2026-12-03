//! A plugin's saved bytes as the project writes them. Formats with structure (XML, JUCE's XML
//! state, Apple property lists, JSON and `key=value` lines) become plain YAML keys, so they can
//! be read and edited. A form is only used when turning it back gives the plugin the same
//! state; anything else stays text, or base64 when it isn't text.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::value::{Tag, TaggedValue};
use serde_yaml_ng::{Mapping, Value};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Blob {
    /// `key=value` lines.
    Fields(#[schemars(with = "serde_json::Value")] Value),
    Json(#[schemars(with = "serde_json::Value")] Value),
    /// An XML document: the root element's name, then its attributes and children as keys.
    Xml(#[schemars(with = "serde_json::Value")] Value),
    /// The XML in a JUCE plugin's state.
    Juce(#[schemars(with = "serde_json::Value")] Value),
    /// An Apple property list.
    Plist(#[schemars(with = "serde_json::Value")] Value),
    Text(String),
    /// JUCE XML that doesn't map onto keys, as written.
    JuceText(String),
    Base64(String),
}

const JUCE_MAGIC: &[u8; 4] = b"VC2!";
const TEXT_KEY: &str = "#text";

fn readable(s: &str) -> bool {
    !s.chars().any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\u{feff}')
}

fn base64(bytes: &[u8]) -> String {
    let text = STANDARD.encode(bytes);
    text.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join("\n")
}

fn unbase64(s: &str) -> Result<Vec<u8>, String> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD.decode(clean).map_err(|e| format!("not valid base64: {e}"))
}

impl Blob {
    pub fn from_bytes(bytes: &[u8]) -> Blob {
        if let Some(xml) = juce_xml(bytes) {
            return match structured_xml(xml) {
                Some(tree) => Blob::Juce(tree),
                None => Blob::JuceText(xml.to_string()),
            };
        }
        let Some(text) = std::str::from_utf8(bytes).ok().filter(|s| readable(s)) else { return Blob::Base64(base64(bytes)) };
        let start = text.trim_start();
        let structured = if start.starts_with('<') {
            plist(text).map(Blob::Plist).or_else(|| structured_xml(text).map(Blob::Xml))
        } else if start.starts_with('{') || start.starts_with('[') {
            json(text).map(Blob::Json)
        } else {
            fields(text).map(Blob::Fields)
        };
        structured.unwrap_or_else(|| Blob::Text(text.to_string()))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        match self {
            Blob::Fields(v) => write_fields(v).map(String::into_bytes),
            Blob::Json(v) => serde_json::to_vec(v).map_err(|e| e.to_string()),
            Blob::Xml(v) => write_xml(v).map(String::into_bytes),
            Blob::Juce(v) => Ok(juce_bytes(&write_xml(v)?)),
            Blob::Plist(v) => write_plist(v).map(String::into_bytes),
            Blob::Text(s) => Ok(s.as_bytes().to_vec()),
            Blob::JuceText(xml) => Ok(juce_bytes(xml)),
            Blob::Base64(s) => unbase64(s),
        }
    }
}

/// The XML in a JUCE plugin's saved state: a magic tag, a length, then the text and a zero.
fn juce_xml(bytes: &[u8]) -> Option<&str> {
    let rest = bytes.strip_prefix(JUCE_MAGIC)?;
    let (len, body) = rest.split_first_chunk::<4>()?;
    let len = u32::from_le_bytes(*len) as usize;
    let xml = body.strip_suffix(&[0])?;
    (len == body.len()).then_some(())?;
    std::str::from_utf8(xml).ok().filter(|s| readable(s))
}

fn juce_bytes(xml: &str) -> Vec<u8> {
    let mut out = JUCE_MAGIC.to_vec();
    out.extend_from_slice(&(xml.len() as u32 + 1).to_le_bytes());
    out.extend_from_slice(xml.as_bytes());
    out.push(0);
    out
}

/// A value from text as YAML shows it: a number or boolean when it reads back as exactly the
/// same text, else a string.
fn scalar(s: &str) -> Value {
    match s {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(n) = s.parse::<i64>()
        && n.to_string() == s
    {
        return Value::Number(n.into());
    }
    if let Ok(f) = s.parse::<f64>()
        && f.is_finite()
        && format!("{f:?}") == s
    {
        return Value::Number(f.into());
    }
    Value::String(s.to_string())
}

fn unscalar(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => format!("{f:?}"),
            _ => return Err(format!("{n} isn't a number")),
        },
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        _ => return Err("expected a single value".into()),
    })
}

fn key(k: &Value) -> Result<String, String> {
    unscalar(k)
}

fn fields(text: &str) -> Option<Value> {
    let body = text.strip_suffix('\n')?;
    let mut m = Mapping::new();
    for line in body.split('\n') {
        let (k, v) = line.split_once('=')?;
        if k.is_empty() || m.insert(Value::String(k.into()), scalar(v)).is_some() {
            return None;
        }
    }
    let v = Value::Mapping(m);
    (write_fields(&v).ok()? == text).then_some(v)
}

fn write_fields(v: &Value) -> Result<String, String> {
    let m = v.as_mapping().ok_or("fields must be keys and values")?;
    m.iter().map(|(k, v)| Ok(format!("{}={}\n", key(k)?, unscalar(v)?))).collect()
}

fn json(text: &str) -> Option<Value> {
    let parsed: serde_json::Value = serde_json::from_str(text).ok()?;
    let v = serde_yaml_ng::to_value(&parsed).ok()?;
    let back: serde_json::Value = serde_json::from_slice(&serde_json::to_vec(&v).ok()?).ok()?;
    (back == parsed).then_some(v)
}

/// An XML element as parsed, without the whitespace between elements.
#[derive(Debug, PartialEq)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    text: Option<String>,
    children: Vec<Element>,
}

fn parse_xml(text: &str) -> Option<Element> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text, opts).ok()?;
    if doc.root().children().any(|n| n.is_comment() || n.is_pi()) {
        return None;
    }
    element(doc.root_element())
}

fn element(n: roxmltree::Node) -> Option<Element> {
    if n.tag_name().namespace().is_some() || n.attributes().any(|a| a.namespace().is_some()) {
        return None;
    }
    let mut children = Vec::new();
    let mut text = String::new();
    for c in n.children() {
        if c.is_element() {
            children.push(element(c)?);
        } else if c.is_text() {
            text.push_str(c.text().unwrap_or_default());
        } else {
            return None;
        }
    }
    let text = match (children.is_empty(), text.trim().is_empty()) {
        (true, _) if !text.is_empty() => Some(text),
        (_, true) => None,
        _ => return None,
    };
    Some(Element { name: n.tag_name().name().to_string(), attrs: n.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect(), text, children })
}

/// An element's attributes and children as keys: a value is an attribute, a map is a child, a
/// list holds children of one name, with a child of only text shown as its text.
fn body(e: &Element) -> Option<Value> {
    if e.attrs.is_empty() && e.children.is_empty() {
        return Some(e.text.as_deref().map_or(Value::Mapping(Mapping::new()), scalar));
    }
    let mut m = Mapping::new();
    for (k, v) in &e.attrs {
        m.insert(Value::String(k.clone()), scalar(v));
    }
    if let Some(t) = &e.text {
        m.insert(Value::String(TEXT_KEY.into()), scalar(t)).is_none().then_some(())?;
    }
    let mut names: Vec<&str> = Vec::new();
    for c in &e.children {
        if !names.contains(&c.name.as_str()) {
            names.push(&c.name);
        }
    }
    for name in names {
        let group: Vec<Value> = e.children.iter().filter(|c| c.name == name).map(body).collect::<Option<_>>()?;
        let value = match <[Value; 1]>::try_from(group) {
            Ok([v @ Value::Mapping(_)]) => v,
            Ok([v]) => Value::Sequence(vec![v]),
            Err(group) => Value::Sequence(group),
        };
        m.insert(Value::String(name.to_string()), value).is_none().then_some(())?;
    }
    Some(Value::Mapping(m))
}

fn unbody(name: String, v: &Value) -> Result<Element, String> {
    let mut e = Element { name, attrs: Vec::new(), text: None, children: Vec::new() };
    let Value::Mapping(m) = v else {
        e.text = Some(unscalar(v)?);
        return Ok(e);
    };
    for (k, v) in m {
        let k = key(k)?;
        match v {
            Value::Mapping(_) => e.children.push(unbody(k, v)?),
            Value::Sequence(items) => {
                for item in items {
                    e.children.push(unbody(k.clone(), item)?);
                }
            }
            _ if k == TEXT_KEY => e.text = Some(unscalar(v)?),
            _ => e.attrs.push((k, unscalar(v)?)),
        }
    }
    Ok(e)
}

fn tree(root: &Element) -> Option<Value> {
    let mut m = Mapping::new();
    m.insert(Value::String(root.name.clone()), body(root)?);
    Some(Value::Mapping(m))
}

fn untree(v: &Value) -> Result<Element, String> {
    match v.as_mapping().map(|m| m.iter().collect::<Vec<_>>()).as_deref() {
        Some([(k, body)]) => unbody(key(k)?, body),
        _ => Err("an XML state needs exactly one root element".into()),
    }
}

fn structured_xml(text: &str) -> Option<Value> {
    let root = parse_xml(text)?;
    let v = tree(&root)?;
    let back = untree(&v).ok()?;
    (back == root && parse_xml(&write_xml(&v).ok()?).as_ref() == Some(&root)).then_some(v)
}

fn escape(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '\n' if attr => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' if attr => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}

fn write_element(e: &Element, out: &mut String) {
    out.push('<');
    out.push_str(&e.name);
    for (k, v) in &e.attrs {
        out.push_str(&format!(" {k}=\"{}\"", escape(v, true)));
    }
    if e.children.is_empty() && e.text.is_none() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    if let Some(t) = &e.text {
        out.push_str(&escape(t, false));
    }
    for c in &e.children {
        write_element(c, out);
    }
    out.push_str(&format!("</{}>", e.name));
}

fn write_xml(v: &Value) -> Result<String, String> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    write_element(&untree(v)?, &mut out);
    out.push('\n');
    Ok(out)
}

/// A property list's values as YAML. Data that holds a readable state shows as that state.
fn plist(text: &str) -> Option<Value> {
    let root = parse_xml(text)?;
    if root.name != "plist" || root.children.len() != 1 {
        return None;
    }
    let v = plist_value(&root.children[0])?;
    let again = parse_xml(&write_plist(&v).ok()?)?;
    (plist_value(again.children.first()?)? == v).then_some(v)
}

fn plist_value(e: &Element) -> Option<Value> {
    let text = e.text.as_deref().unwrap_or_default();
    Some(match e.name.as_str() {
        "dict" => {
            let mut m = Mapping::new();
            for pair in e.children.chunks(2) {
                let [k, v] = pair else { return None };
                if k.name != "key" || m.insert(Value::String(k.text.clone().unwrap_or_default()), plist_value(v)?).is_some() {
                    return None;
                }
            }
            Value::Mapping(m)
        }
        "array" => Value::Sequence(e.children.iter().map(plist_value).collect::<Option<_>>()?),
        "string" => Value::String(text.to_string()),
        "integer" => Value::Number(text.trim().parse::<i64>().ok()?.into()),
        "real" => Value::Number(text.trim().parse::<f64>().ok().filter(|f| f.is_finite())?.into()),
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "date" => Value::Tagged(Box::new(TaggedValue { tag: Tag::new("date"), value: Value::String(text.trim().to_string()) })),
        "data" => serde_yaml_ng::to_value(Blob::from_bytes(&unbase64(text).ok()?)).ok()?,
        _ => return None,
    })
}

fn leaf(name: &str, text: String) -> Element {
    Element { name: name.into(), attrs: Vec::new(), text: Some(text), children: Vec::new() }
}

fn unplist(v: &Value) -> Result<Element, String> {
    let node = |name: &str, children| Element { name: name.into(), attrs: Vec::new(), text: None, children };
    Ok(match v {
        Value::Mapping(m) => node("dict", m.iter().map(|(k, v)| Ok([leaf("key", key(k)?), unplist(v)?])).collect::<Result<Vec<_>, String>>()?.into_iter().flatten().collect()),
        Value::Sequence(items) => node("array", items.iter().map(unplist).collect::<Result<_, _>>()?),
        Value::String(s) => leaf("string", s.clone()),
        Value::Bool(b) => node(if *b { "true" } else { "false" }, Vec::new()),
        Value::Number(n) if n.is_f64() => leaf("real", unscalar(v)?),
        Value::Number(_) => leaf("integer", unscalar(v)?),
        Value::Tagged(t) if t.tag == Tag::new("date") => leaf("date", unscalar(&t.value)?),
        Value::Tagged(_) => leaf("data", STANDARD.encode(serde_yaml_ng::from_value::<Blob>(v.clone()).map_err(|e| e.to_string())?.to_bytes()?)),
        Value::Null => return Err("a property list can't hold an empty value".into()),
    })
}

fn write_plist(v: &Value) -> Result<String, String> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">");
    write_element(&unplist(v)?, &mut out);
    out.push_str("</plist>\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(b: &Blob) -> String {
        crate::yaml::to_string(b).unwrap()
    }

    /// Saved and loaded through YAML, the plugin gets back what it wrote, or the same state.
    fn round_trip(b: &[u8]) -> Blob {
        let blob = Blob::from_bytes(b);
        let text = yaml(&blob);
        let back: Blob = serde_yaml_ng::from_str(&text).unwrap();
        assert_eq!(back, blob, "{text}");
        assert_eq!(Blob::from_bytes(&back.to_bytes().unwrap()), blob, "{text}");
        blob
    }

    fn juce(xml: &str) -> Vec<u8> {
        juce_bytes(xml)
    }

    #[test]
    fn key_value_lines_become_keys() {
        let b = round_trip(b"gain=-6\nmode=2\nname=Warm room\nmix=0.25\n");
        assert_eq!(yaml(&b), "!fields\ngain: -6\nmode: 2\nname: Warm room\nmix: 0.25\n");
        assert_eq!(b.to_bytes().unwrap(), b"gain=-6\nmode=2\nname=Warm room\nmix=0.25\n");
    }

    #[test]
    fn values_keep_their_exact_text() {
        let b = round_trip(b"a=1.0\nb=007\nc=true\nd=1e5\ne=\n");
        assert_eq!(b.to_bytes().unwrap(), b"a=1.0\nb=007\nc=true\nd=1e5\ne=\n");
        assert!(yaml(&b).contains("a: 1.0\nb: '007'\nc: true\n"), "{}", yaml(&b));
    }

    #[test]
    fn a_juce_state_reads_as_keys() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\n<Parameters version=\"2\"><PARAM id=\"gain\" value=\"0.5\"/><PARAM id=\"mix\" value=\"1.0\"/><Editor width=\"640\" height=\"400\"/></Parameters>\n";
        let b = round_trip(&juce(xml));
        let text = yaml(&b);
        assert_eq!(text, "!juce\nParameters:\n  version: 2\n  PARAM:\n    - id: gain\n      value: 0.5\n    - id: mix\n      value: 1.0\n  Editor:\n    width: 640\n    height: 400\n");
        let edited: Blob = serde_yaml_ng::from_str(&text.replace("value: 0.5", "value: 0.75")).unwrap();
        let bytes = edited.to_bytes().unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("<PARAM id=\"gain\" value=\"0.75\"/>"));
    }

    #[test]
    fn xml_that_keys_would_change_stays_as_written() {
        let interleaved = "<s><a/><b/><a/></s>";
        assert_eq!(round_trip(&juce(interleaved)), Blob::JuceText(interleaved.into()));
        assert!(matches!(round_trip(b"<s x=\"1\"><x/></s>"), Blob::Text(_)));
        assert!(matches!(round_trip(b"<s><!-- note --><a/></s>"), Blob::Xml(_) | Blob::Text(_)));
        assert!(matches!(round_trip(b"<s>mixed <b>text</b></s>"), Blob::Text(_)));
    }

    #[test]
    fn plain_xml_with_text_children() {
        let b = round_trip(b"<preset name=\"Lead\"><osc>saw</osc><osc>square</osc><cutoff>1200</cutoff><note>a &amp; b</note></preset>");
        assert_eq!(yaml(&b), "!xml\npreset:\n  name: Lead\n  osc:\n    - saw\n    - square\n  cutoff:\n    - 1200\n  note:\n    - a & b\n");
    }

    #[test]
    fn json_becomes_keys() {
        let b = round_trip(br#"{"gain": -6.5, "bands": [{"f": 100, "q": 0.7}], "name": "Air", "on": true}"#);
        assert_eq!(yaml(&b), "!json\ngain: -6.5\nbands:\n  - f: 100\n    q: 0.7\nname: Air\non: true\n");
    }

    #[test]
    fn a_property_list_shows_its_values_and_the_state_inside() {
        let inner = STANDARD.encode(juce("<P gain=\"0.5\"/>"));
        let raw = STANDARD.encode([0u8, 1, 2, 255]);
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>manufacturer</key>\n\t<integer>1146312000</integer>\n\t<key>name</key>\n\t<string>Untitled</string>\n\t<key>jucePluginState</key>\n\t<data>\n\t{inner}\n\t</data>\n\t<key>data</key>\n\t<data>{raw}</data>\n\t<key>level</key>\n\t<real>0.5</real>\n</dict>\n</plist>\n"
        );
        let b = round_trip(plist.as_bytes());
        let text = yaml(&b);
        assert!(text.starts_with("!plist\nmanufacturer: 1146312000\nname: Untitled\njucePluginState: !juce\n  P:\n    gain: 0.5\ndata: !base64 AAEC/w==\nlevel: 0.5\n"), "{text}");
    }

    #[test]
    fn other_text_and_bytes_survive_exactly() {
        for (bytes, text) in [(&b"line one\nline two"[..], true), (b"  leading spaces\n\n\n", true), (b"", true), (b"windows\r\nlines", false), (&[0, 1, 2, 255, 254], false)] {
            let b = round_trip(bytes);
            assert_eq!(b.to_bytes().unwrap(), bytes);
            assert_eq!(matches!(b, Blob::Text(_)), text, "{b:?}");
        }
        let big: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        assert!(matches!(round_trip(&big), Blob::Base64(_)));
    }
}
