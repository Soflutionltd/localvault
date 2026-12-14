use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("coffre verrouillé")]
    Locked,
    #[error("pair inconnu")]
    Untrusted,
    #[error("jeton d'appairage invalide")]
    BadToken,
    #[error("invitation en attente de l'accord de la personne qui invite")]
    AwaitingApproval,
    #[error("message de synchro illisible")]
    Protocol,
    #[error("trame trop grande")]
    FrameTooLarge,
    #[error("horloge locale illisible")]
    Clock,
    #[error("base des pairs : {0}")]
    Db(String),
    #[error("réseau : {0}")]
    Net(String),
    #[error("entropie indisponible")]
    Entropy,
    #[error(transparent)]
    Core(#[from] vault_core::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn net(err: impl ToString) -> Error {
    Error::Net(err.to_string())
}
