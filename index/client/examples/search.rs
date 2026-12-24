//! `search <rounds> <text>...`: asks the installed index and prints the microseconds of every answer. Driven by scripts/Measure-Files.ps1.
use index_client::{Reply, Request, ask};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let rounds: usize = args.next().unwrap().parse().unwrap();
    let texts: Vec<String> = args.collect();
    for _ in 0..rounds {
        for text in &texts {
            let request = Request::Search { text: text.clone(), folder: String::new(), limit: 200 };
            let start = Instant::now();
            let Ok(Reply::Rows { complete: true, .. }) = ask(&request, Duration::from_secs(5)) else { panic!("the index is not ready") };
            println!("{}", start.elapsed().as_micros());
        }
    }
}
