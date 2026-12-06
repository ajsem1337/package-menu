//! Without the stand-ins the end-to-end tests would run the real makepkg and query the real
//! AUR, so they are not built at all; this says why instead of passing silently.

#[cfg(not(feature = "test-hooks"))]
#[test]
fn end_to_end_tests_need_the_test_hooks() {
    panic!("The end-to-end tests need the stand-ins: run `make test` (cargo test --features test-hooks).");
}
