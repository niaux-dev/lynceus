//! Extractions as Mneme items: stage `extracted`, the method, the source document and a valid
//! record; the same drawing gives the same id. Uses the committed test figures (Perdix fixtures).

use std::path::{Path, PathBuf};

use lynceus::{Confidentiality, ItemOptions, Options};

fn pdf(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../tests/fixtures/perdix/plot_{kind}_000003/figures/fig01.pdf"
    ))
}

fn opts() -> ItemOptions {
    ItemOptions {
        confidentiality: Confidentiality::parse("open").unwrap(),
        at: Some("2026-12-08T00:00:00Z".into()),
        title: None,
    }
}

fn item(kind: &str) -> lynceus::mneme::Item {
    lynceus::extract_item_file(pdf(kind), kind, &Options::default(), &opts()).unwrap()
}

#[test]
fn items_verify_and_carry_the_method() {
    for (kind, mark) in [("line", "line"), ("markers", "markers"), ("hist1d", "hist")] {
        let it = item(kind);
        it.verify().unwrap();
        let core = &it.record["core"];
        assert_eq!(core["stage"], "extracted", "{kind}");
        assert_eq!(core["method"]["name"], "direct", "{kind}");
        assert!(
            core["method"]["detail"]
                .as_str()
                .unwrap()
                .starts_with("lynceus extractor ")
        );
        assert_eq!(core["producer"]["tool"], "lynceus");
        let src = &core["sources"][0];
        assert_eq!(src["format"], "pdf");
        assert!(src["sha256"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(it.record["labels"]["confidentiality"]["level"], "open");
        let series = it.description["series"].as_array().unwrap();
        assert!(!series.is_empty());
        assert!(series.iter().all(|s| s["mark"] == mark), "{kind}");
    }
}

#[test]
fn same_drawing_same_id() {
    assert_eq!(item("markers").id(), item("markers").id());
    assert_ne!(item("markers").id(), item("line").id());
}

#[test]
fn restricted_needs_groups() {
    assert!(Confidentiality::parse("restricted").is_err());
    let c = Confidentiality::parse("restricted:atlas-tracking").unwrap();
    let o = ItemOptions {
        confidentiality: c,
        ..opts()
    };
    let it = lynceus::extract_item_file(pdf("line"), "line", &Options::default(), &o).unwrap();
    assert_eq!(
        it.record["labels"]["confidentiality"]["groups"][0],
        "atlas-tracking"
    );
}
