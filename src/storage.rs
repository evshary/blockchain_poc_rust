use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use crate::{blockchain::Blockchain, connection::Result};

pub fn load_or_create(path: &Path) -> Result<Blockchain> {
    match fs::read(path) {
        Ok(bytes) => decode_chain(path, &bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Blockchain::new()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display()).into()),
    }
}

pub fn load(path: &Path) -> Result<Blockchain> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    decode_chain(path, &bytes)
}

fn decode_chain(path: &Path, bytes: &[u8]) -> Result<Blockchain> {
    let chain: Blockchain = serde_json::from_slice(bytes)
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?;
    if !chain.validate() {
        return Err(format!("invalid blockchain in {}", path.display()).into());
    }
    Ok(chain)
}

pub fn save(path: &Path, snapshot: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(snapshot).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
