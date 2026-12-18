use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => {
            let schema = kazix_core::config::config_serialize_json_schema();
            println!("{}", serde_json::to_string_pretty(&schema).unwrap());
        }
        [flag, root, entry] if flag == "--eval" => {
            let root_path = Path::new(root);
            let cfg = kazix_core::pkl::eval_pkl_path_in_root(root_path, &root_path.join(entry))
                .unwrap_or_else(|err| {
                    eprintln!("{err}");
                    std::process::exit(1);
                });
            println!("{}", serde_json::to_string(&cfg).unwrap());
        }
        _ => {
            eprintln!("usage: emit_schema [--eval <root> <entry>]");
            std::process::exit(2);
        }
    }
}
