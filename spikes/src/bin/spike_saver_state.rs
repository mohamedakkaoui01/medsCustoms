//! What a fresh process learns about energy saver and transparency through
//! the same calls the dock makes (`medscustoms_shell::power::SaverWatch` and
//! `medscustoms_shell::system::transparency_enabled`), to compare with what a
//! long-running dock shows.

use std::{thread::sleep, time::Duration};

fn main() {
    use medscustoms_shell::system::{energy_saver_on, host_backdrop_supported, transparency_enabled};
    println!(
        "before registering: saver {} transparency {}",
        energy_saver_on(),
        transparency_enabled()
    );
    let _watch = medscustoms_shell::power::SaverWatch::new(0);
    sleep(Duration::from_millis(500));
    println!(
        "after Windows' first notice: saver {} backdrop {} transparency {}",
        energy_saver_on(),
        host_backdrop_supported(),
        transparency_enabled()
    );
}
