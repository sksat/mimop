use essiun_testkit::cpu_fixture::load_cpu_tests;
use std::fs;
use std::path::Path;

/// Verify all CPU fixture TOML files parse correctly.
#[test]
fn all_cpu_fixtures_parse() {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cpu");

    let mut count = 0;
    for entry in fs::read_dir(&fixtures_dir).expect("fixtures directory should exist") {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "toml") {
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
            let file = load_cpu_tests(&content)
                .unwrap_or_else(|e| panic!("failed to parse {}: {}", path.display(), e));
            assert!(
                !file.test.is_empty(),
                "{} should have at least one test case",
                path.display()
            );
            for tc in &file.test {
                assert!(
                    !tc.name.is_empty(),
                    "test case in {} has empty name",
                    path.display()
                );
                assert!(
                    !tc.instruction.is_empty(),
                    "test case '{}' in {} has empty instruction",
                    tc.name,
                    path.display()
                );
            }
            count += file.test.len();
        }
    }

    println!("Parsed {} test cases from CPU fixtures", count);
    assert!(count > 0, "should have found at least one fixture file");
}
