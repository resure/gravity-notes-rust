use gn_core::markdown::{blocks_to_markdown, is_round_trip_stable, markdown_to_blocks};

fn check(path: &str) {
    let content = std::fs::read_to_string(path).unwrap();
    let blocks = markdown_to_blocks(&content);
    let stable = is_round_trip_stable(&content, &blocks);
    let back = blocks_to_markdown(&blocks);
    println!(
        "=== {path}\nstable={stable}\nroundtrip==original: {}",
        back == content
    );
    if back != content {
        for (i, (a, b)) in content.lines().zip(back.lines()).enumerate() {
            if a != b {
                println!("first diff line {i}:\n  orig: {a:?}\n  back: {b:?}");
                break;
            }
        }
        println!("orig len {} back len {}", content.len(), back.len());
    }
}

#[test]
fn probe() {
    let vault =
        std::env::var("HOME").unwrap() + "/Library/Application Support/Gravity Notes/demo-vault";
    check(&format!("{vault}/Learning/SQL Performance Notes.md"));
    check(&format!("{vault}/Work/Weekly Review.md"));
}
