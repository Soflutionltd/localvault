import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';

class CategoryMeta {
  final String id;
  final String label;
  final IconData icon;
  final Color color;

  const CategoryMeta({
    required this.id,
    required this.label,
    required this.icon,
    required this.color,
  });
}

const List<CategoryMeta> kCategories = [
  CategoryMeta(id: 'login', label: 'Connexion', icon: Icons.lock_outline_rounded, color: Color(0xFF0F6E56)),
  CategoryMeta(id: 'securenote', label: 'Note sécurisée', icon: Icons.description_outlined, color: Color(0xFFD97706)),
  CategoryMeta(id: 'card', label: 'Carte de crédit', icon: Icons.credit_card_rounded, color: Color(0xFF2563EB)),
  CategoryMeta(id: 'identity', label: 'Identité', icon: Icons.badge_outlined, color: Color(0xFF7C3AED)),
  CategoryMeta(id: 'api', label: 'Identifiants API', icon: Icons.api_rounded, color: Color(0xFF0891B2)),
  CategoryMeta(id: 'ssh', label: 'Clé SSH', icon: Icons.terminal_rounded, color: Color(0xFF334155)),
  CategoryMeta(id: 'server', label: 'Serveur', icon: Icons.dns_outlined, color: Color(0xFF4F46E5)),
  CategoryMeta(id: 'database', label: 'Base de données', icon: Icons.storage_rounded, color: Color(0xFF059669)),
  CategoryMeta(id: 'wifi', label: 'Routeur Wi-Fi', icon: Icons.wifi_rounded, color: Color(0xFF0284C7)),
  CategoryMeta(id: 'bank', label: 'Compte bancaire', icon: Icons.account_balance_outlined, color: Color(0xFFB45309)),
  CategoryMeta(id: 'license', label: 'Licence logicielle', icon: Icons.verified_outlined, color: Color(0xFF9333EA)),
];

CategoryMeta categoryMetaOf(String kind) {
  for (final cat in kCategories) {
    if (cat.id == kind) return cat;
  }
  return kCategories.first;
}

class ItemTemplate {
  final String id;
  /// Wire-compatible vault-core ItemKind (`login`, `securenote`, `card`, etc.).
  final String kind;
  final String label;
  final String group;
  final IconData icon;
  final Color color;
  final bool featured;
  final List<MobileCustomField> defaultFields;

  const ItemTemplate({
    required this.id,
    required this.kind,
    required this.label,
    required this.group,
    required this.icon,
    required this.color,
    this.featured = false,
    this.defaultFields = const [],
  });
}

const List<String> kItemTemplateGroups = [
  'Authentification',
  'Développement',
  'Finance',
  'Matériel et logiciels',
  'Mode de vie',
  'Documents personnels',
];

const List<ItemTemplate> kItemTemplates = [
  // Authentification
  ItemTemplate(
    id: 'login',
    kind: 'login',
    label: 'Connexion',
    group: 'Authentification',
    icon: Icons.key_rounded,
    color: Color(0xFF2563EB),
    featured: true,
  ),
  ItemTemplate(
    id: 'password',
    kind: 'login',
    label: 'Mot de passe',
    group: 'Authentification',
    icon: Icons.password_rounded,
    color: Color(0xFF64748B),
    featured: true,
  ),

  // Développement
  ItemTemplate(
    id: 'api',
    kind: 'api',
    label: 'Identifiants de l\'API',
    group: 'Développement',
    icon: Icons.data_object_rounded,
    color: Color(0xFF0891B2),
    defaultFields: [
      MobileCustomField(name: 'Identifiant / Client ID', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Clé secrète', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Jeton / Token', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Endpoint / URL', value: '', kind: 'url', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'database',
    kind: 'database',
    label: 'Base de données',
    group: 'Développement',
    icon: Icons.storage_rounded,
    color: Color(0xFF059669),
    defaultFields: [
      MobileCustomField(name: 'Type', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Serveur', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Port', value: '5432', kind: 'text', section: ''),
      MobileCustomField(name: 'Base de données', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Utilisateur', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Mot de passe', value: '', kind: 'password', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'ssh',
    kind: 'ssh',
    label: 'Clé SSH',
    group: 'Développement',
    icon: Icons.terminal_rounded,
    color: Color(0xFF334155),
    defaultFields: [
      MobileCustomField(name: 'Clé publique', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Clé privée', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Phrase secrète', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Empreinte', value: '', kind: 'text', section: ''),
    ],
  ),

  // Finance
  ItemTemplate(
    id: 'card',
    kind: 'card',
    label: 'Carte de crédit',
    group: 'Finance',
    icon: Icons.credit_card_rounded,
    color: Color(0xFF0284C7),
    featured: true,
    defaultFields: [
      MobileCustomField(name: 'Nom du titulaire de la carte', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Type', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'N° de vérification', value: '', kind: 'password', section: ''),
      MobileCustomField(name: "Date d'expiration", value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: 'Sécurité'),
    ],
  ),
  ItemTemplate(
    id: 'bank',
    kind: 'bank',
    label: 'Compte bancaire',
    group: 'Finance',
    icon: Icons.account_balance_rounded,
    color: Color(0xFFB45309),
    defaultFields: [
      MobileCustomField(name: 'Nom de la banque', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Titulaire du compte', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'IBAN', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'BIC / SWIFT', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: 'Sécurité'),
    ],
  ),
  ItemTemplate(
    id: 'crypto_wallet',
    kind: 'bank',
    label: 'Portefeuille crypto',
    group: 'Finance',
    icon: Icons.currency_bitcoin_rounded,
    color: Color(0xFFEA580C),
    defaultFields: [
      MobileCustomField(name: 'Réseau / Plateforme', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Adresse publique', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Phrase de récupération (Seed)', value: '', kind: 'password', section: 'Sécurité'),
      MobileCustomField(name: 'Mot de passe / Code PIN', value: '', kind: 'password', section: 'Sécurité'),
    ],
  ),

  // Matériel et logiciels
  ItemTemplate(
    id: 'email',
    kind: 'login',
    label: 'E-mail',
    group: 'Matériel et logiciels',
    icon: Icons.alternate_email_rounded,
    color: Color(0xFF0EA5E9),
    defaultFields: [
      MobileCustomField(name: 'Serveur entrant (IMAP)', value: '', kind: 'text', section: 'Serveurs'),
      MobileCustomField(name: 'Serveur sortant (SMTP)', value: '', kind: 'text', section: 'Serveurs'),
      MobileCustomField(name: 'Port', value: '993', kind: 'text', section: 'Serveurs'),
    ],
  ),
  ItemTemplate(
    id: 'server',
    kind: 'server',
    label: 'Serveur',
    group: 'Matériel et logiciels',
    icon: Icons.dns_rounded,
    color: Color(0xFF4F46E5),
    defaultFields: [
      MobileCustomField(name: 'Hôte / IP', value: '', kind: 'url', section: ''),
      MobileCustomField(name: 'Port', value: '22', kind: 'text', section: ''),
      MobileCustomField(name: 'Utilisateur', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Mot de passe', value: '', kind: 'password', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'license',
    kind: 'license',
    label: 'Licence de logiciel',
    group: 'Matériel et logiciels',
    icon: Icons.verified_rounded,
    color: Color(0xFF9333EA),
    defaultFields: [
      MobileCustomField(name: 'Clé de licence', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Version', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Titulaire', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'E-mail enregistré', value: '', kind: 'email', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'wifi',
    kind: 'wifi',
    label: 'Routeur sans fil',
    group: 'Matériel et logiciels',
    icon: Icons.wifi_rounded,
    color: Color(0xFF0284C7),
    defaultFields: [
      MobileCustomField(name: 'Nom du réseau (SSID)', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Mot de passe Wi-Fi', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Sécurité', value: 'WPA3', kind: 'text', section: ''),
      MobileCustomField(name: 'Adresse IP du routeur', value: '192.168.1.1', kind: 'url', section: 'Administration'),
    ],
  ),

  // Mode de vie
  ItemTemplate(
    id: 'outdoor_license',
    kind: 'identity',
    label: 'Licence extérieure',
    group: 'Mode de vie',
    icon: Icons.terrain_rounded,
    color: Color(0xFF15803D),
    defaultFields: [
      MobileCustomField(name: 'Nom complet', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro de licence', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Valable du', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date d\'expiration', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Région / Organisme', value: '', kind: 'text', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'membership',
    kind: 'identity',
    label: 'Adhésion',
    group: 'Mode de vie',
    icon: Icons.card_membership_rounded,
    color: Color(0xFFD97706),
    defaultFields: [
      MobileCustomField(name: 'Organisation', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Nom du membre', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro de membre', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Date d\'expiration', value: '', kind: 'text', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'rewards',
    kind: 'identity',
    label: 'Récompenses',
    group: 'Mode de vie',
    icon: Icons.loyalty_rounded,
    color: Color(0xFFDB2777),
    defaultFields: [
      MobileCustomField(name: 'Programme', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Nom du titulaire', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro fidélité', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: ''),
    ],
  ),

  // Documents personnels
  ItemTemplate(
    id: 'document',
    kind: 'securenote',
    label: 'Document',
    group: 'Documents personnels',
    icon: Icons.insert_drive_file_rounded,
    color: Color(0xFF2563EB),
    featured: true,
    defaultFields: [
      MobileCustomField(name: 'Référence', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Émetteur', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date', value: '', kind: 'text', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'driver_license',
    kind: 'identity',
    label: 'Permis de conduire',
    group: 'Documents personnels',
    icon: Icons.directions_car_rounded,
    color: Color(0xFF0369A1),
    defaultFields: [
      MobileCustomField(name: 'Nom complet', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro de permis', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Catégories', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date de délivrance', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date d\'expiration', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Pays / Préfecture', value: '', kind: 'text', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'identity',
    kind: 'identity',
    label: 'Identité',
    group: 'Documents personnels',
    icon: Icons.badge_rounded,
    color: Color(0xFF16A34A),
    featured: true,
    defaultFields: [
      MobileCustomField(name: 'Identifiant / Pseudo', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Prénom', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Nom', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'E-mail', value: '', kind: 'email', section: 'Coordonnées'),
      MobileCustomField(name: 'Téléphone', value: '', kind: 'phone', section: 'Coordonnées'),
      MobileCustomField(name: 'Adresse', value: '', kind: 'text', section: 'Coordonnées'),
    ],
  ),
  ItemTemplate(
    id: 'medical_record',
    kind: 'identity',
    label: 'Dossier médical',
    group: 'Documents personnels',
    icon: Icons.medical_services_rounded,
    color: Color(0xFFE11D48),
    defaultFields: [
      MobileCustomField(name: 'Patient', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Groupe sanguin', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Médecin traitant', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Mutuelle / Assurance', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Allergies / Traitements', value: '', kind: 'text', section: 'Santé'),
    ],
  ),
  ItemTemplate(
    id: 'passport',
    kind: 'identity',
    label: 'Passeport',
    group: 'Documents personnels',
    icon: Icons.menu_book_rounded,
    color: Color(0xFF1D4ED8),
    defaultFields: [
      MobileCustomField(name: 'Nom complet', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro de passeport', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Nationalité', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date de naissance', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date de délivrance', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Date d\'expiration', value: '', kind: 'text', section: ''),
    ],
  ),
  ItemTemplate(
    id: 'securenote',
    kind: 'securenote',
    label: 'Note sécurisée',
    group: 'Documents personnels',
    icon: Icons.note_alt_rounded,
    color: Color(0xFFD97706),
    featured: true,
  ),
  ItemTemplate(
    id: 'ssn',
    kind: 'identity',
    label: 'Numéro de sécurité sociale',
    group: 'Documents personnels',
    icon: Icons.shield_outlined,
    color: Color(0xFF7C3AED),
    defaultFields: [
      MobileCustomField(name: 'Nom complet', value: '', kind: 'text', section: ''),
      MobileCustomField(name: 'Numéro de sécurité sociale', value: '', kind: 'password', section: ''),
      MobileCustomField(name: 'Organisme / Caisse', value: '', kind: 'text', section: ''),
    ],
  ),
];

List<ItemTemplate> get kFeaturedItemTemplates {
  const order = ['login', 'securenote', 'card', 'identity', 'password', 'document'];
  final byId = {for (final t in kItemTemplates) t.id: t};
  return [for (final id in order) if (byId[id] != null) byId[id]!];
}

class SsoProviderMeta {
  final String id;
  final String label;
  final IconData icon;
  final Color color;

  const SsoProviderMeta({
    required this.id,
    required this.label,
    required this.icon,
    required this.color,
  });
}

const List<SsoProviderMeta> kSsoProviders = [
  SsoProviderMeta(id: 'Google', label: 'Google', icon: Icons.g_mobiledata_rounded, color: Color(0xFF4285F4)),
  SsoProviderMeta(id: 'Apple', label: 'Apple', icon: Icons.apple_rounded, color: Color(0xFF111827)),
  SsoProviderMeta(id: 'GitHub', label: 'GitHub', icon: Icons.code_rounded, color: Color(0xFF24292F)),
  SsoProviderMeta(id: 'Microsoft', label: 'Microsoft', icon: Icons.window_rounded, color: Color(0xFF0078D4)),
  SsoProviderMeta(id: 'X', label: 'X', icon: Icons.tag_rounded, color: Color(0xFF0F172A)),
  SsoProviderMeta(id: 'Facebook', label: 'Facebook', icon: Icons.facebook_rounded, color: Color(0xFF1877F2)),
  SsoProviderMeta(id: 'LinkedIn', label: 'LinkedIn', icon: Icons.work_outline_rounded, color: Color(0xFF0A66C2)),
  SsoProviderMeta(id: 'Okta', label: 'Okta / SSO', icon: Icons.verified_user_rounded, color: Color(0xFF007DC1)),
];

SsoProviderMeta? ssoProviderMetaOf(String? provider) {
  if (provider == null || provider.trim().isEmpty) return null;
  final norm = provider.trim().toLowerCase();
  for (final p in kSsoProviders) {
    if (p.id.toLowerCase() == norm || p.label.toLowerCase() == norm) {
      return p;
    }
  }
  return SsoProviderMeta(
    id: provider.trim(),
    label: provider.trim(),
    icon: Icons.login_rounded,
    color: const Color(0xFF2563EB),
  );
}

class VaultIconMeta {
  final String id;
  final String label;
  final IconData icon;
  final Color color;

  const VaultIconMeta({
    required this.id,
    required this.label,
    required this.icon,
    required this.color,
  });
}

const List<VaultIconMeta> kVaultIcons = [
  VaultIconMeta(id: 'default', label: 'Standard', icon: Icons.shield_rounded, color: Color(0xFF0071E3)),
  VaultIconMeta(id: 'personal', label: 'Personnel', icon: Icons.person_rounded, color: Color(0xFF2563EB)),
  VaultIconMeta(id: 'work', label: 'Travail', icon: Icons.work_rounded, color: Color(0xFF0F766E)),
  VaultIconMeta(id: 'family', label: 'Famille', icon: Icons.home_rounded, color: Color(0xFF16A34A)),
  VaultIconMeta(id: 'finance', label: 'Finance', icon: Icons.account_balance_rounded, color: Color(0xFFD97706)),
  VaultIconMeta(id: 'dev', label: 'Tech / Dev', icon: Icons.terminal_rounded, color: Color(0xFF4F46E5)),
  VaultIconMeta(id: 'travel', label: 'Voyage', icon: Icons.flight_rounded, color: Color(0xFF0284C7)),
  VaultIconMeta(id: 'shared', label: 'Équipe', icon: Icons.groups_rounded, color: Color(0xFF7C3AED)),
  VaultIconMeta(id: 'heart', label: 'Favoris', icon: Icons.favorite_rounded, color: Color(0xFFE11D48)),
  VaultIconMeta(id: 'star', label: 'Important', icon: Icons.star_rounded, color: Color(0xFFEAB308)),
  VaultIconMeta(id: 'key', label: 'Clés', icon: Icons.vpn_key_rounded, color: Color(0xFF0891B2)),
  VaultIconMeta(id: 'folder', label: 'Archives', icon: Icons.folder_rounded, color: Color(0xFF64748B)),
];

VaultIconMeta vaultIconMetaOf(String? iconKey, {required bool isPersonal}) {
  if (iconKey != null && iconKey.isNotEmpty) {
    for (final v in kVaultIcons) {
      if (v.id == iconKey) return v;
    }
  }
  return isPersonal ? kVaultIcons[1] : kVaultIcons[7];
}

/// The Wi-Fi password among the fields of a router, or null: an admin password, an API key or a token is not one.
String? wifiPasswordOf(List<MobileCustomField> fields) {
  final otherSecret = RegExp(r'admin|cl[eé] api|api key|jeton|token', caseSensitive: false);
  for (final f in fields) {
    if (f.kind == 'password' && f.value.isNotEmpty && !otherSecret.hasMatch(f.name)) return f.value;
  }
  return null;
}

/// Fields offered by "Ajouter un champ". Keys and tokens use the `password` kind so that every app masks them.
const List<({String label, String name, String kind})> addableFieldChoices = [
  (label: 'Champ texte', name: '', kind: 'text'),
  (label: 'Mot de passe', name: 'Mot de passe', kind: 'password'),
  (label: 'Clé API', name: 'Clé API', kind: 'password'),
  (label: "Jeton d'accès", name: "Jeton d'accès", kind: 'password'),
];

List<MobileCustomField> defaultFieldsForKind(String kind) {
  switch (kind) {
    case 'card':
      return const [
        MobileCustomField(name: 'Nom du titulaire de la carte', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Type', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Numéro', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'N° de vérification', value: '', kind: 'password', section: ''),
        MobileCustomField(name: "Date d'expiration", value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: 'Sécurité'),
      ];
    case 'identity':
      return const [
        MobileCustomField(name: 'Identifiant / Pseudo', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Prénom', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Nom', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'E-mail', value: '', kind: 'email', section: 'Coordonnées'),
        MobileCustomField(name: 'Téléphone', value: '', kind: 'phone', section: 'Coordonnées'),
        MobileCustomField(name: 'Adresse', value: '', kind: 'text', section: 'Coordonnées'),
      ];
    case 'api':
      return const [
        MobileCustomField(name: 'Identifiant / Client ID', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Clé secrète', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Jeton / Token', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Endpoint / URL', value: '', kind: 'url', section: ''),
      ];
    case 'ssh':
      return const [
        MobileCustomField(name: 'Clé publique', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Clé privée', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Phrase secrète', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Empreinte', value: '', kind: 'text', section: ''),
      ];
    case 'server':
      return const [
        MobileCustomField(name: 'Hôte / IP', value: '', kind: 'url', section: ''),
        MobileCustomField(name: 'Port', value: '22', kind: 'text', section: ''),
        MobileCustomField(name: 'Utilisateur', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Mot de passe', value: '', kind: 'password', section: ''),
      ];
    case 'database':
      return const [
        MobileCustomField(name: 'Type', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Serveur', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Port', value: '5432', kind: 'text', section: ''),
        MobileCustomField(name: 'Base de données', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Utilisateur', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Mot de passe', value: '', kind: 'password', section: ''),
      ];
    case 'wifi':
      return const [
        MobileCustomField(name: 'Nom du réseau (SSID)', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Mot de passe Wi-Fi', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Sécurité', value: 'WPA3', kind: 'text', section: ''),
        MobileCustomField(name: 'Adresse IP du routeur', value: '192.168.1.1', kind: 'url', section: 'Administration'),
      ];
    case 'bank':
      return const [
        MobileCustomField(name: 'Nom de la banque', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Titulaire du compte', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'IBAN', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'BIC / SWIFT', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Code PIN', value: '', kind: 'password', section: 'Sécurité'),
      ];
    case 'license':
      return const [
        MobileCustomField(name: 'Clé de licence', value: '', kind: 'password', section: ''),
        MobileCustomField(name: 'Version', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'Titulaire', value: '', kind: 'text', section: ''),
        MobileCustomField(name: 'E-mail enregistré', value: '', kind: 'email', section: ''),
      ];
    default:
      return const [];
  }
}

String buildWifiQrPayload(String ssid, String password, String security) {
  String escape(String value) =>
      value.replaceAll('\\', '\\\\').replaceAll(';', '\\;').replaceAll(',', '\\,').replaceAll(':', '\\:');
  final secUpper = security.toUpperCase();
  final type = password.isEmpty
      ? 'nopass'
      : (secUpper.contains('WEP') ? 'WEP' : 'WPA');
  return 'WIFI:T:$type;S:${escape(ssid)};P:${escape(password)};;';
}
