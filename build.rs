fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=alpsnip.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/app.ico", "1");
        res.set_manifest_file("alpsnip.manifest");
        res.set("CompanyName", "Alphan Kılıçaslan");
        res.set("ProductName", "AlpSnip");
        res.set("FileDescription", "AlpSnip Ekran Görüntüsü Aracı");
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.compile().expect("kaynak derlenemedi");
    }
}
