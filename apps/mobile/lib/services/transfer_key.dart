import 'dart:convert';

/// A projection of the Apple exchange payload. Only the chosen credential is
/// passed to the store. Passwords, TOTP seeds, notes and other accounts stay out.
class TransferKey {
  final String site;
  final String username;
  final Map<String, dynamic> _credential;
  final int? _created;

  TransferKey._(this.site, this.username, this._credential, this._created);

  static List<TransferKey> read(String payload) {
    try {
      return _parse(jsonDecode(payload) as Map<String, dynamic>);
    } on TypeError {
      throw const FormatException('Unsupported exchange');
    }
  }

  static List<TransferKey> _parse(Map<String, dynamic> root) {
    final keys = <TransferKey>[];
    for (final account in root['accounts'] as List) {
      if (account is! Map<String, dynamic>) {
        throw const FormatException('Unsupported account');
      }
      for (final item in account['items'] as List) {
        if (item is! Map<String, dynamic>) {
          throw const FormatException('Unsupported entry');
        }
        for (final field in item['credentials'] as List) {
          if (field is! Map<String, dynamic>) {
            throw const FormatException('Unsupported credential');
          }
          if (field['type'] != 'passkey') continue;
          final site = field['rpId'] as String;
          final username = field['userName'] as String;
          if (site.isEmpty ||
              username.trim().isEmpty ||
              !RegExp(r'^[a-zA-Z0-9.-]+$').hasMatch(site) ||
              ['credentialId', 'key', 'userHandle'].any(
                (key) =>
                    field[key] is! String || (field[key] as String).isEmpty,
              )) {
            throw const FormatException('Incomplete passkey');
          }
          keys.add(
            TransferKey._(site, username, field, item['creationAt'] as int?),
          );
        }
      }
    }
    return keys;
  }

  String selectedPayload({required String vaultId}) => jsonEncode({
    'selectedVaultId': vaultId,
    'exporter': 'Credential Exchange',
    'items': [
      {
        'title': site,
        if (_created != null) 'creationAt': _created,
        'credentials': [
          {
            for (final key in [
              'type',
              'credentialId',
              'rpId',
              'userName',
              'userDisplayName',
              'userHandle',
              'key',
            ])
              if (_credential.containsKey(key)) key: _credential[key],
          },
        ],
      },
    ],
  });
}
