//! Writes `src/time_zones.txt` from the system's time zone database (`/usr/share/zoneinfo`, with
//! `tzdata.zi` in it, as Debian and Ubuntu package it):
//! `cargo run --example gen_time_zones > src/time_zones.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::{fs, io};

const DIR: &str = "/usr/share/zoneinfo";

fn main() -> io::Result<()> {
    let source = fs::read_to_string(format!("{DIR}/tzdata.zi"))?;
    let version = source.lines().next().and_then(|l| l.strip_prefix("# version ")).unwrap_or("unknown");
    let mut by_rule: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for line in source.lines() {
        // `Z name …` is a zone, `L target name` another name of one.
        let mut words = line.split(' ');
        let name = match words.next() {
            Some("Z") => words.next(),
            Some("L") => words.nth(1),
            _ => None,
        };
        let Some(name) = name.filter(|n| *n != "Factory") else { continue };
        // A compiled zone ends with the rule for every year to come, on a line of its own.
        let file = fs::read(format!("{DIR}/{name}"))?;
        let rule = file.trim_ascii_end().rsplit(|b| *b == b'\n').next().unwrap_or_default();
        by_rule.entry(String::from_utf8_lossy(rule).into_owned()).or_default().insert(name);
    }
    println!("# tzdata {version}, written by examples/gen_time_zones.rs");
    for (rule, names) in by_rule {
        println!("{rule} {}", Vec::from_iter(names).join(" "));
    }
    Ok(())
}
