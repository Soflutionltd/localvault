use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("message illisible")]
    Protocol,
    #[error("trame trop grande")]
    FrameTooLarge,
    #[error("appairage refusé")]
    Denied,
    #[error("coffre verrouillé ou application fermée")]
    Unavailable,
    #[error("entropie indisponible")]
    Entropy,
    #[error("fichier local : {0}")]
    Io(String),
    #[error("chiffrement : {0}")]
    Crypto(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value.to_string())
    }
}
