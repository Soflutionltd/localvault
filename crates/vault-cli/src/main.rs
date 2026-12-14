use std::path::PathBuf;

use clap::{Parser, Subcommand};
use vault_core::{
    decode_public_key, encode_public_key, generate_password, totp_now, IdentityPublic, ItemDraft,
    ItemKind, KdfParams, OnePuxImportMode, PasswordOptions, Role, Store, VaultKind,
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(name = "localvault", about = "Gestionnaire de mots de passe local")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Crée un fichier de coffre
    Init {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
    },
    /// Affiche la clé publique de cet appareil
    Pubkey {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
    },
    /// Crée un coffre personnel ou partagé
    CreateVault {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        name: String,
        #[arg(long, value_parser = ["personal", "shared"])]
        kind: String,
    },
    /// Invite un membre par ses clés publiques hexadécimales
    Invite {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        vault: String,
        #[arg(long)]
        ed25519: String,
        #[arg(long)]
        x25519: String,
        #[arg(long, value_parser = ["owner", "editor", "readonly", "autofill"])]
        role: String,
    },
    /// Ajoute une entrée
    AddItem {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        vault: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        secret: Option<String>,
        #[arg(long)]
        totp: Option<String>,
    },
    /// Liste les entrées d'un coffre
    List {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        vault: String,
    },
    /// Calcule le code 2FA courant d'une URI otpauth
    Totp {
        #[arg(long)]
        uri: String,
    },
    /// Génère un mot de passe
    GenPassword {
        #[arg(long, default_value_t = 20)]
        length: usize,
    },
    /// Importe un CSV 1Password
    ImportCsv {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        vault: String,
        #[arg(long)]
        csv: PathBuf,
    },
    /// Importe un export complet 1Password (.1pux)
    Import1Pux {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        /// Coffre cible unique (si omis, recrée les coffres 1Password à l'identique)
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        file: PathBuf,
    },
    /// Exporte une sauvegarde chiffrée
    ExportBackup {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        passphrase: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Exporte les données et clés d'accès (passkeys) au format FIDO CXF (.cxf)
    ExportCxf {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Restaure une sauvegarde chiffrée
    ImportBackup {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        passphrase: String,
        #[arg(long)]
        input: PathBuf,
    },
}

fn main() {
    if let Err(err) = run() {
        eprintln!("erreur : {err}");
        std::process::exit(1);
    }
}

fn run() -> vault_core::Result<()> {
    match Cli::parse().command {
        Command::Init { path, password } => {
            Store::create(&path, &master(password)?, &KdfParams::default())?;
            println!("coffre créé");
        }
        Command::Pubkey { path, password } => {
            let store = open_store(&path, password)?;
            let identity = store.identity()?;
            println!("ed25519 {}", encode_public_key(&identity.ed25519));
            println!("x25519 {}", encode_public_key(&identity.x25519));
        }
        Command::CreateVault {
            path,
            password,
            name,
            kind,
        } => {
            let mut store = open_store(&path, password)?;
            let kind = if kind == "shared" {
                VaultKind::Shared
            } else {
                VaultKind::Personal
            };
            let id = store.create_vault(&name, kind)?;
            println!("{id}");
        }
        Command::Invite {
            path,
            password,
            vault,
            ed25519,
            x25519,
            role,
        } => {
            let mut store = open_store(&path, password)?;
            let vault_id = find_vault(&store, &vault)?;
            let role = Role::parse(&role).ok_or(vault_core::Error::BadRole)?;
            // A protected vault's members change only from the desktop app, behind the account's
            // two-factor code and the person at the computer.
            if store.is_protected(vault_id)? {
                return Err(vault_core::Error::Message(
                    "ce coffre est protégé : invitez depuis l'app LocalVault sur ordinateur".into(),
                ));
            }
            store.invite(
                vault_id,
                &IdentityPublic {
                    ed25519: decode_public_key(&ed25519)?,
                    x25519: decode_public_key(&x25519)?,
                },
                role,
            )?;
            println!("membre invité");
        }
        Command::AddItem {
            path,
            password,
            vault,
            title,
            url,
            username,
            secret,
            totp,
        } => {
            let mut store = open_store(&path, password)?;
            let vault_id = find_vault(&store, &vault)?;
            let item = store.put_item(
                vault_id,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title,
                    urls: url.into_iter().collect(),
                    username: username.unwrap_or_default(),
                    password: Zeroizing::new(secret.unwrap_or_default()),
                    totp_uri: totp.map(Zeroizing::new),
                    notes: Zeroizing::new(String::new()),
                    custom_fields: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )?;
            println!("{}", item.id);
        }
        Command::List {
            path,
            password,
            vault,
        } => {
            let store = open_store(&path, password)?;
            let vault_id = find_vault(&store, &vault)?;
            for item in store.list_items(vault_id)? {
                println!("{}\t{}\t{}", item.title, item.username, item.urls.join(","));
            }
        }
        Command::Totp { uri } => {
            let code = totp_now(&uri)?;
            println!("{}", code.code);
        }
        Command::GenPassword { length } => {
            let options = PasswordOptions {
                length,
                ..PasswordOptions::default()
            };
            println!("{}", generate_password(options)?);
        }
        Command::ImportCsv {
            path,
            password,
            vault,
            csv,
        } => {
            let mut store = open_store(&path, password)?;
            let vault_id = find_vault(&store, &vault)?;
            let text = std::fs::read_to_string(&csv).map_err(|err| vault_core::Error::Csv(err.to_string()))?;
            let count = store.import_1password_csv(vault_id, &text)?;
            println!("{count}");
        }
        Command::Import1Pux {
            path,
            password,
            vault,
            file,
        } => {
            let mut store = open_store(&path, password)?;
            let mode = match vault {
                Some(name) => OnePuxImportMode::SingleVault(find_vault(&store, &name)?),
                None => OnePuxImportMode::PreserveVaults,
            };
            let report = store.import_1password_1pux_file(&file, mode)?;
            println!(
                "{} élément(s) importé(s), {} archivé(s), {} coffre(s) créé(s)",
                report.imported,
                report.archived,
                report.vaults_created.len()
            );
        }
        Command::ExportBackup {
            path,
            password,
            passphrase,
            output,
        } => {
            let store = open_store(&path, password)?;
            let bytes = store.export_backup(&passphrase)?;
            std::fs::write(&output, bytes).map_err(|err| vault_core::Error::Db(err.to_string()))?;
            println!("sauvegarde écrite");
        }
        Command::ExportCxf {
            path,
            password,
            vault,
            output,
        } => {
            let store = open_store(&path, password)?;
            let target_vault = match vault {
                Some(raw) => Some(
                    uuid::Uuid::parse_str(&raw)
                        .map_err(|err| vault_core::Error::Message(format!("UUID invalide : {err}")))?,
                ),
                None => None,
            };
            let exported = store.export_cxf_json(target_vault, None)?;
            std::fs::write(&output, exported.json.as_bytes())
                .map_err(|err| vault_core::Error::Db(err.to_string()))?;
            println!(
                "{} élément(s) et {} clé(s) d'accès exporté(s)",
                exported.items_exported, exported.passkeys_exported
            );
        }
        Command::ImportBackup {
            path,
            passphrase,
            input,
        } => {
            let bytes = std::fs::read(&input).map_err(|err| vault_core::Error::Db(err.to_string()))?;
            Store::restore_backup(&path, &passphrase, &bytes)?;
            println!("sauvegarde restaurée");
        }
    }
    Ok(())
}

/// Opens a vault on this computer. Like the app, it refuses a vault whose account has a
/// two-factor code this computer has never been shown: the app asks for it once.
fn open_store(path: &std::path::Path, password: Option<String>) -> vault_core::Result<Store> {
    let mut store = Store::open(path, &master(password)?)?;
    store.set_app(vault_core::AppKind::Cli);
    let device_id = machine_uid::get().map_err(|err| {
        vault_core::Error::Message(format!("identifiant de cet ordinateur illisible : {err}"))
    })?;
    store.set_device_id(&device_id)?;
    if store.needs_totp_on_this_device()? {
        return Err(vault_core::Error::Message(
            "nouvel appareil : ouvrez d'abord ce compte dans l'app LocalVault de cet ordinateur, le code 2FA y est demandé une fois".into(),
        ));
    }
    Ok(store)
}

fn master(password: Option<String>) -> vault_core::Result<String> {
    if let Some(password) = password {
        return Ok(password);
    }
    std::env::var("LOCALVAULT_PASSWORD").map_err(|_| {
        vault_core::Error::Message("mot de passe manquant : --password ou LOCALVAULT_PASSWORD".into())
    })
}

fn find_vault(store: &Store, name_or_id: &str) -> vault_core::Result<uuid::Uuid> {
    if let Ok(id) = uuid::Uuid::parse_str(name_or_id) {
        return Ok(id);
    }
    store
        .list_vaults()?
        .into_iter()
        .find(|vault| vault.name == name_or_id)
        .map(|vault| vault.id)
        .ok_or(vault_core::Error::VaultNotFound)
}
