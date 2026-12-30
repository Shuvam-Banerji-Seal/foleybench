//! Writes a project in every format: `cargo run --example write -- PROJECT FOLDER`

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = foley_core::load(std::path::Path::new(&a[1])).expect("project");
    for k in foley_link::Kind::ALL {
        let name = format!("{}/{k:?}.{}", a[2], k.ending());
        std::fs::write(&name, k.write(&p)).expect("write");
        println!("{name}");
    }
}
