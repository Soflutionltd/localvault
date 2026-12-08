# LocalVault sur Mac et Chrome

L'application et l'extension parlent uniquement sur cette machine. Il n'y a pas de serveur, pas de port HTTP et pas de compte en ligne. Le coffre est le fichier `~/.localvault/vault.db`. La synchro Wi-Fi utilise le réseau local.

## Application Mac

Depuis la racine du dépôt :

```bash
cargo build -p vault-desktop -p vault-native-host
cargo run -p vault-desktop
```

Au premier lancement, créez le coffre avec un mot de passe maître d'au moins 8 caractères. La dérivation prend quelques secondes. Cochez Touch ID pour que les ouvertures suivantes lisent ce mot de passe dans le Trousseau, protégé par `kSecAccessControlBiometryCurrentSet`. Le coffre se verrouille tout seul après 5 minutes sans action. Un secret copié est effacé du presse-papiers au bout de 30 secondes, si le presse-papiers contient encore ce secret.

L'écran principal permet de créer un coffre personnel ou partagé, chercher une entrée, enregistrer un login avec un secret TOTP, générer un mot de passe, importer un CSV 1Password, afficher le QR d'appairage Wi-Fi, coller celui de l'autre appareil et lancer une synchro.

## Extension Chrome

1. Ouvrez `chrome://extensions`.
2. Activez le mode développeur.
3. Choisissez « Charger l'extension non empaquetée » et sélectionnez le dossier `apps/chrome-extension`.
4. Copiez l'identifiant affiché sous LocalVault. Il fait 32 lettres de a à p.
5. Dans l'application, indiquez le chemin de `vault-native-host` (après `cargo build`, il est à côté de `vault-desktop` dans `target/debug`) et cet identifiant, puis cliquez sur « Installer l'hôte Chrome ».
6. Au premier message, l'application demande d'autoriser l'hôte. Acceptez-le. Les connexions suivantes de la même clé repartent sans redemander.
7. Rechargez l'extension.

Sur un champ de connexion, une suggestion s'ouvre dans un shadow DOM fermé. Rien n'est rempli au chargement de la page. Un clic remplit l'identifiant et le mot de passe, puis clique sur Suivant, Continuer, Connexion, Sign in ou Log in. Ce clic est annulé s'il y a un CAPTCHA, un formulaire d'inscription, un champ obligatoire encore vide, ou si l'action du formulaire part vers un autre domaine. Le choix reste en mémoire 45 secondes pour enchaîner un code TOTP. Le popup de l'extension copie un mot de passe ou un code, règle le clic automatique pour le site, et propose d'enregistrer un mot de passe tapé à la main.

Les cadres d'une autre origine sont ignorés.

## Vérifier sans empaqueter

```bash
cargo test -p vault-desktop -p vault-native-host
node --test apps/chrome-extension/detect.test.cjs
cd apps/desktop && npm install && npx tsc --noEmit
```

Ne lancez pas `cargo tauri build` ni un build de distribution : ces commandes préparent un paquet à installer, ce n'est pas le contrôle local.
