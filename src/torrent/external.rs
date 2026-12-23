use std::error::Error;

pub fn open_magnet_in_default_client(magnet: &str) -> Result<(), Box<dyn Error + Send + Sync>> {
    use crate::system_open::{Action, open};
    open(Action::Open, magnet.as_ref())?;
    Ok(())
}
