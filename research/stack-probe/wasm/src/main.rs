mod probe;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        for kind in probe::kinds() {
            println!("{kind}");
        }
        return;
    }
    let n: usize = args[2].parse().unwrap();
    let r: usize = args.get(3).map_or(0, |a| a.parse().unwrap());
    let every = args.get(4).is_some_and(|a| a == "every");
    let run = || probe::run(&args[1], n, r, every);
    let (code, message) = match args.get(6) {
        Some(kib) => twig::value::stack::with_stack_size(kib.parse::<usize>().unwrap() * 1024, run),
        None => run(),
    };
    if args.get(5).is_some_and(|a| a == "v") || code >= 4 {
        println!("{code} {}", message.chars().take(300).collect::<String>());
    }
    std::process::exit(code);
}
