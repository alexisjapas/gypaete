//! Writes the Kotlin side of the interface, from the library once it is
//! built: see `build-phone` in the development shell for Android.

fn main() {
    uniffi::uniffi_bindgen_main();
}
