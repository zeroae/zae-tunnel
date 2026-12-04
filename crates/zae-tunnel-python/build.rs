// An extension module links no libpython; on macOS the linker is told that Python's
// symbols are there when the module is loaded. maturin does the same for a wheel, and
// this lets `cargo build --workspace` link it too.
fn main() {
    pyo3_build_config::add_extension_module_link_args();
}
