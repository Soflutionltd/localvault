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
