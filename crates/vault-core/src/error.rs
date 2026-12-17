use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Multiple matching entries. Select a single vault or resolve the duplicates before importing.")]
    AmbiguousImport,
    #[error("mot de passe incorrect")]
    BadPassword,
    #[error("coffre verrouillé")]
    Locked,
    #[error("coffre introuvable")]
    VaultNotFound,
    #[error("entrée introuvable")]
    ItemNotFound,
    #[error("accès refusé")]
    AccessDenied,
    #[error("clé de coffre absente pour cette version")]
    NoVaultKey,
    #[error("signature invalide")]
    BadSignature,
    #[error("données chiffrées illisibles")]
    Corrupt,
    #[error("paramètres de dérivation refusés")]
    WeakKdf,
    #[error("mot de passe trop court")]
    ShortPassword,
    #[error("dernier propriétaire : révocation refusée")]
    LastOwner,
    #[error("membre déjà présent")]
    AlreadyMember,
    #[error("membre introuvable")]
    MemberNotFound,
    #[error("rôle invalide pour cette action")]
    BadRole,
    #[error("générateur : {0}")]
    Password(String),
    #[error("code 2FA illisible : {0}")]
    Totp(String),
    #[error("import CSV : {0}")]
    Csv(String),
    #[error("import 1Password (.1pux) : {0}")]
    Import1Pux(String),
    #[error("sauvegarde illisible")]
    BadBackup,
    #[error("fichier de coffre déjà présent")]
    AlreadyExists,
    #[error("horloge logique incohérente")]
    Clock,
    #[error("base locale : {0}")]
    Db(String),
    #[error("chiffrement : {0}")]
    Crypto(String),
    #[error("entropie indisponible")]
    Entropy,
    #[error("{0}")]
    Message(String),
}

impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Db(value.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
