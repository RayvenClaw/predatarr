//! The files for Unraid's Community Apps (docs/unraid.md) agree with predatarr: a port, path or
//! variable renamed in one place only fails here, not on somebody's server.

use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

const TEMPLATE: &str = include_str!("../templates/predatarr.xml");
const PROFILE: &str = include_str!("../ca_profile.xml");
const CONFIGURATION: &str = include_str!("../docs/configuration.md");

struct Element {
    name: String,
    attrs: HashMap<String, String>,
    text: String,
}

fn element(e: &BytesStart) -> Element {
    let attrs = e
        .attributes()
        .map(|a| {
            let a = a.unwrap();
            let value = a.normalized_value(XmlVersion::Implicit1_0).unwrap().into_owned();
            (a.key.as_ref().to_owned(), value)
        })
        .collect();
    Element { name: e.name().as_ref().to_owned(), attrs, text: String::new() }
}

/// Every element in document order, with the text directly in it.
fn parse(xml: &str) -> Vec<Element> {
    let mut reader = Reader::from_str(xml);
    let (mut all, mut open) = (Vec::new(), Vec::new());
    loop {
        match reader.read_event().unwrap() {
            Event::Start(e) => {
                open.push(all.len());
                all.push(element(&e));
            }
            Event::Empty(e) => all.push(element(&e)),
            Event::Text(t) => {
                if let Some(&at) = open.last() {
                    all[at].text.push_str(t.trim());
                }
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    assert!(open.is_empty(), "an element is not closed");
    all
}

fn text<'a>(all: &'a [Element], name: &str) -> &'a str {
    let found: Vec<_> = all.iter().filter(|e| e.name == name).collect();
    assert_eq!(found.len(), 1, "exactly one <{name}>");
    assert!(!found[0].text.is_empty(), "<{name}> is empty");
    &found[0].text
}

#[test]
fn the_settings_of_the_template_exist() {
    let all = parse(TEMPLATE);
    let configs: Vec<_> = all.iter().filter(|e| e.name == "Config").collect();
    let targets = |kind: &str| -> Vec<&str> {
        configs.iter().filter(|c| c.attrs["Type"] == kind).map(|c| c.attrs["Target"].as_str()).collect()
    };
    assert_eq!(targets("Port"), ["9797"]);
    assert_eq!(text(&all, "WebUI"), "https://[IP]:[PORT:9797]");
    assert_eq!(targets("Path"), ["/data", "/data/offline"]);
    for name in targets("Variable") {
        assert!(CONFIGURATION.contains(&format!("`{name}`")), "{name} is not in docs/configuration.md");
    }
    for c in &configs {
        for attr in ["Name", "Target", "Default", "Mode", "Description", "Type", "Display", "Required", "Mask"] {
            assert!(c.attrs.contains_key(attr), "{:?} lacks {attr}", c.attrs.get("Name"));
        }
        assert!(c.text.is_empty(), "a published template holds no values");
    }
    for secret in ["PREDATARR_SECRET_KEY", "PREDATARR_ADMIN_PASSWORD"] {
        let c = configs.iter().find(|c| c.attrs["Target"] == secret).unwrap();
        assert_eq!((c.attrs["Default"].as_str(), c.attrs["Required"].as_str()), ("", "true"), "{secret}");
        assert_eq!(c.attrs["Mask"], "true", "{secret}");
    }
}

#[test]
fn the_container_is_hardened_and_can_write_to_appdata() {
    let all = parse(TEMPLATE);
    assert_eq!(text(&all, "Privileged"), "false");
    let params: Vec<_> = text(&all, "ExtraParams").split(' ').collect();
    assert_eq!(params, ["--user=99:100", "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges:true"]);
}

#[test]
fn every_picture_is_a_file_of_this_repository() {
    let (template, profile) = (parse(TEMPLATE), parse(PROFILE));
    text(&template, "Icon");
    text(&profile, "Profile");
    for e in template.iter().chain(&profile).filter(|e| ["Icon", "Screenshot", "Photo"].contains(&e.name.as_str())) {
        let path = e.text.strip_prefix("https://raw.githubusercontent.com/RayvenClaw/predatarr/main/");
        let path = path.unwrap_or_else(|| panic!("{} is on another host", e.text));
        assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path).is_file(), "{path} does not exist");
    }
}
