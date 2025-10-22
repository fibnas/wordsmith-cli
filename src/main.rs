// src/main.rs
use chrono::Local;
use clap::Parser;
use gen_alpha_dictionary::dictionary;
use reqwest::blocking;
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

/// Word lookup CLI: formal defs, Urban Dict, synonyms/antonyms, logs.
#[derive(Parser, Debug)]
#[command(name = "wordsmith-cli")]
struct Args {
    /// The word to define
    #[arg(required = false)]
    word: Option<String>,

    /// View the log instead of looking up a word
    #[arg(long)]
    log: bool,

    /// Run formal dictionary lookup
    #[arg(long)]
    formal: bool,

    /// Run Urban Dictionary lookup
    #[arg(long)]
    urban: bool,

    /// Run thesaurus (synonyms/antonyms)
    #[arg(long)]
    thesaurus: bool,

    /// Run Gen Alpha dictionary lookup
    #[arg(long)]
    gen_alpha: bool,

    /// Do not record this lookup
    #[arg(long)]
    no_log: bool,

    /// Directory for log.md and log.jsonl
    #[arg(long, default_value = "~/.local/share/wordsmith-cli")]
    log_dir: String,
}

// ---- Helpers ----
fn http_get_json(url: &str) -> Option<Value> {
    let resp = blocking::get(url).ok()?;
    let text = resp.text().ok()?;
    serde_json::from_str(&text).ok()
}

fn score_def(def: &str, pos: &str) -> i32 {
    let t = def.to_lowercase();
    let mut score = 0;
    let everyday = ["adjective", "adverb"];
    if everyday.contains(&pos) {
        score += 3;
    }
    let good_kw = [
        "flawless",
        "without flaw",
        "precise",
        "ideal",
        "complete",
        "impeccable",
    ];
    if good_kw.iter().any(|k| t.contains(k)) {
        score += 4;
    }
    let odd_kw = [
        "grammar", "flower", "biology", "anatomy", "stamens", "pistils",
    ];
    if odd_kw.iter().any(|k| t.contains(k)) {
        score -= 6;
    }
    if def.len() > 220 {
        score -= 1;
    }
    score
}

fn clean_line(line: &str, pos: &str) -> String {
    let known = [
        "adjective",
        "adverb",
        "noun",
        "verb",
        "interjection",
        "pronoun",
        "preposition",
        "conjunction",
    ];
    let prefix = if known.contains(&pos) && !pos.is_empty() {
        format!("{}: ", pos)
    } else {
        "".into()
    };
    let mut out = prefix + line.trim();
    if out.len() > 280 {
        out.truncate(280);
    }
    out
}

// ---- Lookups ----
fn get_formal_defs(word: &str) -> (Vec<String>, HashSet<String>, HashSet<String>) {
    let url = format!("https://api.dictionaryapi.dev/api/v2/entries/en/{}", word);
    let data = match http_get_json(&url) {
        Some(v) => v,
        None => return (vec![], HashSet::new(), HashSet::new()),
    };

    let mut scored_defs: Vec<(i32, String, String, Vec<String>, Vec<String>)> = vec![];

    if let Some(arr) = data.as_array() {
        if let Some(first) = arr.first() {
            if let Some(meanings) = first.get("meanings").and_then(|m| m.as_array()) {
                for m in meanings {
                    let pos = m
                        .get("partOfSpeech")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(defs) = m.get("definitions").and_then(|x| x.as_array()) {
                        for d in defs {
                            if let Some(dd) = d.get("definition").and_then(|x| x.as_str()) {
                                let text = clean_line(dd, &pos);
                                let score = score_def(&text, &pos);
                                let syns = d
                                    .get("synonyms")
                                    .and_then(|x| x.as_array())
                                    .map(|xs| {
                                        xs.iter()
                                            .filter_map(|s| s.as_str().map(|s| s.to_string()))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                let ants = d
                                    .get("antonyms")
                                    .and_then(|x| x.as_array())
                                    .map(|xs| {
                                        xs.iter()
                                            .filter_map(|s| s.as_str().map(|s| s.to_string()))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                scored_defs.push((score, text, pos.clone(), syns, ants));
                            }
                        }
                    }
                }
            }
        }
    }

    scored_defs.sort_by(|a, b| b.0.cmp(&a.0));
    let filtered: Vec<_> = scored_defs.into_iter().filter(|t| t.0 >= 0).collect();

    let mut defs = Vec::new();
    let mut syns = HashSet::new();
    let mut ants = HashSet::new();
    for (_sc, text, _pos, s_list, a_list) in filtered.into_iter().take(3) {
        if !text.is_empty() && defs.len() < 3 {
            defs.push(text);
        }
        for s in s_list {
            syns.insert(s);
        }
        for a in a_list {
            ants.insert(a);
        }
    }
    (defs, syns, ants)
}

fn get_urban_def(word: &str) -> (Vec<String>, String) {
    let url = format!("https://api.urbandictionary.com/v0/define?term={}", word);
    let data = match http_get_json(&url) {
        Some(v) => v,
        None => return (vec![], "".into()),
    };

    if let Some(list) = data.get("list").and_then(|l| l.as_array()) {
        if let Some(top) = list.first() {
            let def = top
                .get("definition")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .replace("\r", " ")
                .replace("\t", " ");
            let ex = top
                .get("example")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .replace("\r", " ")
                .replace("\t", " ");
            let wrap = textwrap::wrap(&def, 80)
                .into_iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>();
            let wrap_ex = textwrap::wrap(&ex, 80)
                .into_iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>();
            return (
                wrap.into_iter().take(5).collect(),
                wrap_ex.into_iter().take(3).collect::<Vec<_>>().join("\n"),
            );
        }
    }
    (vec![], "".into())
}

fn datamuse_list(url: &str, cap: usize) -> Vec<String> {
    let mut full_url = url.to_string();
    if !url.contains("md=") {
        if url.contains("?") {
            full_url.push_str("&md=p,f");
        } else {
            full_url.push_str("?md=p,f");
        }
    }
    let data = match http_get_json(&full_url) {
        Some(v) => v,
        None => return vec![],
    };
    let mut items: Vec<(i32, String)> = vec![];
    if let Some(arr) = data.as_array() {
        for item in arr {
            if let Some(w) = item.get("word").and_then(|x| x.as_str()) {
                let score = item.get("score").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                items.push((score, w.to_lowercase()));
            }
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    items.into_iter().map(|(_, w)| w).take(cap).collect()
}

fn get_gen_alpha_def(word: &str) -> Option<String> {
    let dict_url = "https://raw.githubusercontent.com/crnicholson/gen_alpha_dictionary/refs/heads/master/dict.json";
    let dict: Value = dictionary::parse_web_json(dict_url).ok()?;
    dictionary::define_word(&dict, word).map(|s| s.to_string()).ok()
}

// ---- Logging ----
fn ensure_dir(p: &PathBuf) {
    fs::create_dir_all(p).unwrap_or_default();
}

fn write_markdown_log(dir_path: &PathBuf, row: &str) {
    let path = dir_path.join("log.md");
    if !path.exists() {
        let header = "# Wordsmith Log\n\n| Date | Word | Definition | Synonyms | Antonyms |\n|---|---|---|---|---|\n";
        fs::write(&path, header).unwrap();
    }
    let mut f = OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(row.as_bytes()).unwrap();
}

fn write_jsonl_log(dir_path: &PathBuf, row: &serde_json::Value) {
    let path = dir_path.join("log.jsonl");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap();
    f.write_all(row.to_string().as_bytes()).unwrap();
    f.write_all(b"\n").unwrap();
}

// ---- Main ----
fn main() {
    let args = Args::parse();
    if args.log {
        let log_dir = shellexpand::tilde(&args.log_dir).to_string();
        let log_path = PathBuf::from(log_dir).join("log.md");
        if !log_path.exists() {
            println!("No log found at {}", log_path.display());
            return;
        }
        // Try to run glow with wider width
        match Command::new("glow").arg("--width").arg("200").arg(&log_path).output() {
            Ok(output) if output.status.success() => {
                print!("{}", String::from_utf8_lossy(&output.stdout));
            }
            _ => {
                // Fallback to just printing the file
                match fs::read_to_string(&log_path) {
                    Ok(content) => println!("{}", content),
                    Err(e) => eprintln!("Failed to read log: {}", e),
                }
            }
        }
    } else {
        let word = args.word.as_ref().expect("Word is required unless --log is used").trim().to_lowercase();

        let run_all = !args.formal && !args.urban && !args.thesaurus && !args.gen_alpha;
        let run_formal = run_all || args.formal;
        let run_urban = run_all || args.urban;
        let run_thesaurus = run_all || args.thesaurus;
        let run_gen_alpha = run_all || args.gen_alpha;

        let mut defs = Vec::new();
        let mut syns = HashSet::new();
        let mut ants = HashSet::new();
        let mut ud_defs = Vec::new();
        let mut ud_ex = String::new();
        let mut gen_alpha_def = None;

        if run_formal {
            let (d, s, a) = get_formal_defs(&word);
            defs = d;
            syns = s;
            ants = a;
        }

        if run_urban {
            let (ud, ex) = get_urban_def(&word);
            ud_defs = ud;
            ud_ex = ex;
        }

        if run_thesaurus {
            if syns.is_empty() {
                syns.extend(datamuse_list(
                    &format!("https://api.datamuse.com/words?rel_syn={}", word),
                    15,
                ));
            }
            if ants.is_empty() {
                ants.extend(datamuse_list(
                    &format!("https://api.datamuse.com/words?rel_ant={}", word),
                    15,
                ));
            }
        }

        if run_gen_alpha {
            gen_alpha_def = get_gen_alpha_def(&word);
        }

        let bold = "\x1b[1m";
        let dim = "\x1b[2m";
        let reset = "\x1b[0m";
        println!("{bold}Definition of \"{word}\":{reset}");
        let mut has_defs = false;
        if run_formal && !defs.is_empty() {
            for (i, line) in defs.iter().enumerate() {
                println!("  {}. {}", i + 1, line);
            }
            has_defs = true;
        }
        if run_urban && !ud_defs.is_empty() {
            for (i, line) in ud_defs.iter().enumerate() {
                println!("  {}. {}", i + 1, line);
            }
            has_defs = true;
        }
        if run_gen_alpha {
            if let Some(gen_def) = &gen_alpha_def {
                println!("  {}", gen_def);
                has_defs = true;
            }
        }
        if !has_defs {
            println!("  (no definition found)");
        }

        if !ud_ex.is_empty() {
            println!("\n{bold}Example:{reset}");
            for ln in ud_ex.lines() {
                println!("  {}", ln);
            }
        }

        let syn_line = syns.iter().cloned().collect::<Vec<_>>().join(", ");
        let ant_line = ants.iter().cloned().collect::<Vec<_>>().join(", ");

        println!(
            "\n{bold}Synonyms:{reset}\n  {}",
            if syn_line.is_empty() {
                "(none found)".into()
            } else {
                syn_line.clone()
            }
        );
        println!(
            "\n{bold}Antonyms:{reset}\n  {}",
            if ant_line.is_empty() {
                "(none found)".into()
            } else {
                ant_line.clone()
            }
        );
        println!("\n{dim}Source: dictionaryapi.dev / urbandictionary.com / datamuse.com{reset}");

        if !args.no_log {
            let ts = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            let primary_def = defs.get(0).or(ud_defs.get(0)).or(gen_alpha_def.as_ref()).cloned().unwrap_or_default();
            let row_md = format!(
                "| {} | {} | {} | {} | {} |\n",
                ts,
                word,
                primary_def.replace("|", "/"),
                syn_line.replace("|", "/"),
                ant_line.replace("|", "/")
            );
            let row_json = serde_json::json!({
                "date": ts,
                "word": word,
                "definition": primary_def,
                "synonyms": syn_line,
                "antonyms": ant_line,
                "has_formal": !defs.is_empty(),
                "has_urban": !ud_defs.is_empty(),
                "has_gen_alpha": gen_alpha_def.is_some()
            });
            let log_dir = shellexpand::tilde(&args.log_dir).to_string();
            let path = PathBuf::from(log_dir);
            ensure_dir(&path);
            write_markdown_log(&path, &row_md);
            write_jsonl_log(&path, &row_json);
        }
    }
}
