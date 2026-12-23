fn main() {
    let counter = std::hint::black_box(42_i32);
    std::hint::black_box(counter);
    #[cfg(verify_dap_env)]
    assert_eq!(std::env::var("WINC_DEBUG_TEST").as_deref(), Ok("a=b c"));
}
