import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/src/rust/api/vault.dart';

void main() {
  test('all 11 categories have unique ids and metadata', () {
    expect(kCategories.length, 11);
    final ids = kCategories.map((c) => c.id).toSet();
    expect(ids.length, 11);
    expect(categoryMetaOf('wifi').label, 'Routeur Wi-Fi');
    expect(categoryMetaOf('unknown').id, 'login');
  });

  test('default fields populate structured templates', () {
    expect(defaultFieldsForKind('card').length, greaterThanOrEqualTo(5));
    expect(defaultFieldsForKind('wifi').any((f) => f.name.contains('SSID')), isTrue);
    expect(defaultFieldsForKind('ssh').any((f) => f.kind == 'password'), isTrue);
  });

  test('API keys and tokens can be added to any item and stay masked', () {
    expect(addableFieldChoices.singleWhere((c) => c.name == 'Clé API ou jeton').kind, 'password');
  });

  test('the Wi-Fi password is never an API key, a token or the admin password', () {
    MobileCustomField secret(String name, String value) =>
        MobileCustomField(name: name, value: value, kind: 'password', section: '');
    expect(
      wifiPasswordOf([
        secret('Mot de passe admin', 'admin'),
        secret('Mot de passe Wi-Fi', 'wifi'),
        secret('Clé API', 'key'),
        secret("Jeton d'accès", 'token'),
      ]),
      'wifi',
    );
    expect(wifiPasswordOf([secret('Clé API', 'key')]), isNull);
    expect(wifiPasswordOf([secret('Clé API ou jeton', 'key')]), isNull);
  });

  test('Wi-Fi QR payload escapes special characters cleanly', () {
    expect(
      buildWifiQrPayload('Maison;5G', r'a:b\c', 'WPA3'),
      r'WIFI:T:WPA;S:Maison\;5G;P:a\:b\\c;;',
    );
    expect(
      buildWifiQrPayload('Invite', '', 'WPA2'),
      'WIFI:T:nopass;S:Invite;P:;;',
    );
  });
}
