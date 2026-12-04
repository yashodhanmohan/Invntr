#[test]
fn about_reports_lifecraft() {
    let mut s = bench_life_engine::Session::new();
    let r = bench_life_engine::execute(&mut s, "app.about", &serde_json::json!({})).unwrap();
    assert_eq!(r["name"], "LifeCraft");
}

#[test]
fn unknown_command_is_an_error_not_a_panic() {
    let mut s = bench_life_engine::Session::new();
    assert!(bench_life_engine::execute(&mut s, "nope", &serde_json::json!(null)).is_err());
}
