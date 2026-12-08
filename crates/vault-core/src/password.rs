use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug)]
pub struct PasswordOptions {
    pub length: usize,
    pub lower: bool,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 20,
            lower: true,
            upper: true,
            digits: true,
            symbols: true,
        }
    }
}

pub fn generate_password(options: PasswordOptions) -> Result<String> {
    if !(8..=128).contains(&options.length) {
        return Err(Error::Password(
            "longueur entre 8 et 128 caractères".into(),
        ));
    }
    let mut classes: Vec<&[u8]> = Vec::new();
    if options.lower {
        classes.push(b"abcdefghijklmnopqrstuvwxyz");
    }
    if options.upper {
        classes.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    }
    if options.digits {
        classes.push(b"0123456789");
    }
    if options.symbols {
        classes.push(b"!@#$%^&*-_=+?");
    }
    if classes.is_empty() {
        return Err(Error::Password("aucune classe de caractères".into()));
    }
    if options.length < classes.len() {
        return Err(Error::Password(
            "longueur trop courte pour les classes demandées".into(),
        ));
    }
    let mut chars = Vec::with_capacity(options.length);
    for class in &classes {
        chars.push(class[random_below(class.len())?]);
    }
    let alphabet: Vec<u8> = classes.iter().flat_map(|class| class.iter().copied()).collect();
    while chars.len() < options.length {
        chars.push(alphabet[random_below(alphabet.len())?]);
    }
    fisher_yates(&mut chars)?;
    String::from_utf8(chars).map_err(|_| Error::Password("utf-8".into()))
}

fn random_below(max: usize) -> Result<usize> {
    if max == 0 {
        return Err(Error::Password("classe vide".into()));
    }
    let max = max as u64;
    let zone = u64::MAX - (u64::MAX % max);
    loop {
        let mut buf = [0u8; 8];
        getrandom::fill(&mut buf).map_err(|_| Error::Entropy)?;
        let value = u64::from_le_bytes(buf);
        if value < zone {
            return Ok((value % max) as usize);
        }
    }
}

fn fisher_yates(chars: &mut [u8]) -> Result<()> {
    if chars.len() < 2 {
        return Ok(());
    }
    for index in (1..chars.len()).rev() {
        let swap = random_below(index + 1)?;
        chars.swap(index, swap);
    }
    Ok(())
}
