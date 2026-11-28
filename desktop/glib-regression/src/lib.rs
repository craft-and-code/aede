//! Host-opt-in / Linux-default regression for the GTK3 GLib string iterator.
#[cfg(all(test, any(target_os = "linux", feature = "host-glib")))]
#[path = "variant_tests.rs"]
mod tests;
