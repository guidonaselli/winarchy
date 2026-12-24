//! The reader on its own, for tests; the apps run it from their own program.

fn main() {
    let argument = std::env::args().nth(1);
    if argument.as_deref() == Some(winarchy_archive::rar::WORKER_ARGUMENT) {
        winarchy_archive::rar::worker();
    }
}
