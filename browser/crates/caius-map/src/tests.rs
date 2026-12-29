use super::*;

fn f(path: &str, text: &str) -> SourceFile {
    SourceFile { path: path.into(), text: text.into() }
}

fn linked(m: &ProjectMap, a: &str, b: &str) -> Option<Proof> {
    let (a, b) = (m.file(a)?, m.file(b)?);
    m.links.iter().find(|l| l.from == a && l.to == b).map(|l| l.proof)
}

fn workspace() -> Vec<SourceFile> {
    vec![
        f("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        f(
            "crates/my-store/Cargo.toml",
            "[package]\nname = \"my-store\"\ndescription = \"Keeps everything in SQLite\"\n",
        ),
        f(
            "crates/my-store/src/lib.rs",
            "//! Storage.\nmod rows;\npub use rows::RowReader;\npub struct Store;\nimpl Store {\n    pub fn open(path: &str) -> Self { Store }\n}\n",
        ),
        f(
            "crates/my-store/src/rows.rs",
            "/* fn hidden() {} */\npub struct RowReader { n: u8 }\nfn quiet() { let s = \"fn fake() {\"; }\n",
        ),
        f("crates/my-app/Cargo.toml", "[package]\nname = \"my-app\"\n"),
        f(
            "crates/my-app/src/main.rs",
            "use my_store::{Store, RowReader};\nmod ui;\nfn main() { let s = Store::open(\"x\"); }\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\n",
        ),
        f(
            "crates/my-app/src/ui.rs",
            "use super::main;\npub fn draw<'a>(x: &'a str) -> char { 'x' }\npub enum Tone { Loud }\n",
        ),
    ]
}

#[test]
fn rust_symbols_ignore_comments_strings_and_tests() {
    let m = ProjectMap::build("w", &workspace());
    let names: Vec<&str> = m.files.iter().flat_map(|f| f.symbols.iter().map(|s| s.name.as_str())).collect();
    for want in ["Store", "open", "RowReader", "quiet", "main", "draw", "Tone"] {
        assert!(names.contains(&want), "{want} missing in {names:?}");
    }
    for not in ["hidden", "fake", "helper"] {
        assert!(!names.contains(&not), "{not} should not be a symbol");
    }
    let open = m.find("open", 1)[0].1;
    assert_eq!((open.kind.as_str(), open.owner.as_deref(), open.line), ("method", Some("Store"), 6));
}

#[test]
fn rust_links_reach_the_file_that_declares_the_name() {
    let m = ProjectMap::build("w", &workspace());
    assert_eq!(linked(&m, "crates/my-app/src/main.rs", "crates/my-store/src/lib.rs"), Some(Proof::Stated));
    assert_eq!(linked(&m, "crates/my-app/src/main.rs", "crates/my-store/src/rows.rs"), Some(Proof::Stated));
    assert_eq!(linked(&m, "crates/my-app/src/main.rs", "crates/my-app/src/ui.rs"), Some(Proof::Stated));
    let app = m.parts.iter().find(|p| p.name == "my-app").unwrap();
    let store = m.parts.iter().find(|p| p.name == "my-store").unwrap();
    assert_eq!(app.kind, "program");
    assert_eq!(store.about.as_deref(), Some("Keeps everything in SQLite"));
    assert!(m.part_links.iter().any(|l| l.from == app.id && l.to == store.id));
    assert!(!m.part_links.iter().any(|l| l.from == store.id && l.to == app.id));
}

#[test]
fn script_python_go_c_and_java_imports() {
    let m = ProjectMap::build(
        "mixed",
        &[
            f("web/package.json", "{\"name\":\"web\"}"),
            f(
                "web/src/App.tsx",
                "import {\n  Button,\n} from './ui/button';\nimport { api } from \"@/lib/api\";\nexport default function App() { return null }\n",
            ),
            f("web/src/ui/button.tsx", "export const Button = (p: { a: string }) => null;\n"),
            f(
                "web/src/lib/api.ts",
                "export class Api {\n  async load(id: string) {\n    if (id) { return 1 }\n  }\n}\nexport const api = new Api();\n",
            ),
            f("py/pkg/__init__.py", ""),
            f(
                "py/pkg/core.py",
                "\"\"\"Runs the jobs.\"\"\"\nfrom .util import clean\nclass Runner:\n    def start(self):\n        def inner():\n            pass\n",
            ),
            f("py/pkg/util.py", "def clean(x):\n    return x\n"),
            f("svc/go.mod", "module example.com/svc\n"),
            f("svc/main.go", "package main\nimport (\n\t\"fmt\"\n\t\"example.com/svc/db\"\n)\nfunc main() {}\n"),
            f("svc/db/db.go", "package db\ntype Pool struct{}\nfunc (p *Pool) Get() {}\n"),
            f("c/main.c", "#include \"list.h\"\nint main(void) {\n  return 0;\n}\n"),
            f("c/list.h", "struct list {\n  int n;\n};\n"),
            f(
                "j/src/com/x/Main.java",
                "import com.x.util.Clock;\npublic class Main {\n  public static void main(String[] a) {\n  }\n}\n",
            ),
            f("j/src/com/x/util/Clock.java", "public class Clock {\n  long now() {\n    return 1;\n  }\n}\n"),
        ],
    );
    for (a, b) in [
        ("web/src/App.tsx", "web/src/ui/button.tsx"),
        ("web/src/App.tsx", "web/src/lib/api.ts"),
        ("py/pkg/core.py", "py/pkg/util.py"),
        ("svc/main.go", "svc/db/db.go"),
        ("c/main.c", "c/list.h"),
        ("j/src/com/x/Main.java", "j/src/com/x/util/Clock.java"),
    ] {
        assert_eq!(linked(&m, a, b), Some(Proof::Stated), "{a} -> {b}");
    }
    let has = |n: &str, k: &str| m.find(n, 1).first().is_some_and(|(_, s)| s.name == n && s.kind == k);
    for (n, k) in [
        ("App", "function"),
        ("Button", "function"),
        ("Api", "class"),
        ("load", "method"),
        ("Runner", "class"),
        ("start", "method"),
        ("Get", "method"),
        ("Pool", "type"),
        ("now", "method"),
    ] {
        assert!(has(n, k), "{n} should be a {k}: {:?}", m.find(n, 1));
    }
    assert!(m.find("inner", 1).is_empty());
    assert!(m.files[m.file("py/pkg/core.py").unwrap()].about.as_deref().unwrap().starts_with("Runs the jobs"));
}

#[test]
fn only_changed_files_are_parsed_again() {
    let mut files = workspace();
    let mut m = Mapper::default();
    m.update("w", &files);
    assert_eq!(m.parsed, files.len());
    m.update("w", &files);
    assert_eq!(m.parsed, 0);
    files[3].text.push_str("pub fn added() {}\n");
    let map = m.update("w", &files);
    assert_eq!(m.parsed, 1);
    assert_eq!(map.find("added", 1).len(), 1);
}

#[test]
fn text_for_the_model_keeps_to_its_budget_and_follows_the_task() {
    let m = ProjectMap::build("w", &workspace());
    for budget in [80, 200, 400, 2000] {
        assert!(tokens(m.for_model(budget, "").len()) <= budget + 45, "budget {budget}");
    }
    let t = m.for_model(2000, "");
    assert!(t.contains("```mermaid") && t.contains("6: pub fn open(path: &str) -> Self"), "{t}");
    assert_eq!(m.files[m.ranked("fix the tone in draw")[0]].path, "crates/my-app/src/ui.rs");
    let t = m.for_model(2000, "fix the tone in draw");
    assert!(t.contains("## Files that fit the task\n\n- crates/my-app/src/ui.rs: draw 2, Tone 3\n"), "{t}");
}

#[test]
fn drawing_puts_users_above_and_boxes_apart() {
    let m = ProjectMap::build("w", &workspace());
    let d = draw::place(&m);
    assert_eq!(d.boxes.len(), m.parts.len());
    let y = |n: &str| d.boxes.iter().find(|b| m.parts[b.part].name == n).unwrap().y;
    assert!(y("my-app") < y("my-store"));
    for (i, a) in d.boxes.iter().enumerate() {
        for b in &d.boxes[i + 1..] {
            assert!((a.x - b.x).abs() >= draw::BOX_W || (a.y - b.y).abs() >= draw::BOX_H, "boxes overlap");
        }
    }
    assert!(draw::svg(&m).ends_with("</svg>\n"));
}

#[test]
fn a_change_reaches_everything_above_it() {
    let m = ProjectMap::build("w", &workspace());
    let far = m.reach(m.file("crates/my-store/src/rows.rs").unwrap());
    assert!(far.iter().any(|(i, d)| m.files[*i].path == "crates/my-app/src/main.rs" && *d == 1));
    assert!(m.look("my-store").contains("Used by: my-app"));
    assert!(m.look("nothing_like_this").contains("Search the text"));
}

#[test]
fn a_shared_word_does_not_link_packages_that_cannot_see_each_other() {
    let mut files = workspace();
    // my-store never names my-app in its manifest, so mentioning a type of it proves nothing.
    files[2].text.push_str("// see ToneOfVoice\nfn odd(x: ToneOfVoice) {}\n");
    files[6].text.push_str("pub struct ToneOfVoice;\n");
    let m = ProjectMap::build("w", &files);
    assert_eq!(linked(&m, "crates/my-store/src/lib.rs", "crates/my-app/src/ui.rs"), None);
}

#[test]
fn an_exact_name_beats_a_word_that_only_contains_it() {
    let mut files = workspace();
    files[3].text.push_str("pub struct DrawLimits;\n");
    let m = ProjectMap::build("w", &files);
    let first = m.fitting("make draw faster when it should", 3);
    assert_eq!(m.files[first[0].0].path, "crates/my-app/src/ui.rs", "{first:?}");
}
