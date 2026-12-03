// `sqlx::migrate!` embeds packages/db/migrations at build time: rebuild when they change.
fn main() {
    println!("cargo:rerun-if-changed=../../packages/db/migrations");
}
