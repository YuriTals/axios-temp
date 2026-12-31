fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set("ProductName", "Axios Temp");
    res.set("FileDescription", "Axios Temp");
    res.compile().expect("falha ao embutir o ícone");
}
