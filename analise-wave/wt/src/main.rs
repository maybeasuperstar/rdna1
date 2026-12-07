// local-only: translate console .cdxil with a given host wave width; writes <out>/<stem>.dxil
use std::{env, fs, path::Path};
fn main() {
    let a: Vec<String> = env::args().collect();
    let wave: u32 = a[1].parse().unwrap();
    let out = Path::new(&a[2]);
    fs::create_dir_all(out).unwrap();
    victory_shader::emit::set_host_max_wave(wave);
    victory_shader::emit::set_host_rdna(true);
    let (mut ok, mut bad) = (0, 0);
    for f in &a[3..] {
        let p = Path::new(f);
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        let bytes = fs::read(p).unwrap();
        match victory_shader::emit::translate(&bytes) {
            Ok(h) => { fs::write(out.join(format!("{stem}.dxil")), &h.dxil).unwrap(); ok += 1; }
            Err(e) => { println!("ERR {stem}: {e}"); bad += 1; }
        }
    }
    println!("ok={ok} err={bad}");
}
