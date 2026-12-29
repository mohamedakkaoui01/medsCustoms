//! Registers medsCustoms's logon task through the Task Scheduler API (what
//! `autostart::set` now does) for the given medscustoms.exe, and reports.
//! `spike_autostart <path to medscustoms.exe>` or `spike_autostart off`.

fn main() -> anyhow::Result<()> {
    let arg = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: spike_autostart <medscustoms.exe path | off>"))?;
    let target = (arg != "off").then_some(arg.as_str());
    match medscustoms_shell::autostart::set(target) {
        Ok(()) => println!("ok; is_enabled = {}", medscustoms_shell::autostart::is_enabled()),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
