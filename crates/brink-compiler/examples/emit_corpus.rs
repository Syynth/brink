//! PROTOTYPE: emit ink JSON for every `story.ink` under argv[1] into argv[2].
#![allow(clippy::pedantic, clippy::unwrap_used, clippy::print_stdout)]
static MSG: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
use std::path::{Path, PathBuf};
fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    let mut es: Vec<_> = std::fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    es.sort();
    for p in es {
        if p.is_dir() {
            walk(&p, out)
        } else if p.file_name().unwrap() == "story.ink" {
            out.push(p)
        }
    }
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (root, dst) = (PathBuf::from(&a[1]), PathBuf::from(&a[2]));
    let mut v = vec![];
    walk(&root, &mut v);
    std::panic::set_hook(Box::new(|i| {
        *MSG.lock().unwrap() = i.to_string();
    }));
    let (mut ok, mut err, mut pan) = (0, 0, 0);
    for p in v {
        let rel = p
            .parent()
            .unwrap()
            .strip_prefix(&root)
            .unwrap()
            .to_path_buf();
        let d = dst.join(&rel);
        std::fs::create_dir_all(&d).unwrap();
        let ps = p.to_string_lossy().to_string();
        let r = std::panic::catch_unwind(|| {
            brink_compiler::compile_to_json(&ps, |q| std::fs::read_to_string(q))
        });
        match r {
            Ok(Ok(j)) => {
                ok += 1;
                std::fs::write(d.join("out.json"), serde_json::to_string(&j).unwrap()).unwrap()
            }
            Ok(Err(e)) => {
                err += 1;
                std::fs::write(d.join("err.txt"), format!("{e:?}")).unwrap()
            }
            Err(_) => {
                pan += 1;
                std::fs::write(d.join("panic.txt"), MSG.lock().unwrap().clone()).unwrap()
            }
        }
    }
    println!("ok={ok} compile_err={err} panic={pan}");
}
