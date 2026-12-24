//! The reader on its own, for tests; the apps run it from their own program.

fn main() {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(winarchy_archive::rar::WORKER_ARGUMENT) {
        winarchy_archive::rar::worker(arguments);
    }
}
