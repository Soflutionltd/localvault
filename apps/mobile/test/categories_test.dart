import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/src/rust/api/vault.dart';

void main() {
  test('all editors offer optional localized fields with stable storage kinds', () {
    for (final language in ['en', 'fr', 'es', 'it', 'de', 'pt']) {
      final choices = fieldChoicesFor(language);
      expect(choices.map((choice) => choice.label).toSet().length, choices.length);
      for (final key in ['SIRET', 'SIREN', 'D-U-N-S']) {
        expect(choices.singleWhere((choice) => choice.name == key).kind, 'text');
      }
      expect(choices.where((choice) => choice.kind == 'date'), hasLength(2));
    }
    expect(fieldChoicesFor('fr').singleWhere((choice) => choice.name == 'Date de naissance').kind, 'date');
    expect(fieldChoicesFor('unknown'), fieldChoicesFor('en'));
  });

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

  test('cards offer one billing address, preserving imported and localised fields', () {
    const saved = MobileCustomField(name: 'Billing ZIP', value: '01234', kind: 'text', section: 'Billing address');
    const shipping = MobileCustomField(name: 'City', value: 'Demo', kind: 'text', section: 'Versand');
    expect(withCardBillingFields([shipping], 'en').where((field) => field.name == 'City').length, 2);
    final fields = withCardBillingFields([saved], 'fr');
    expect(fields.length, 6);
    expect(fields.first.value, '01234');
    expect(fields.map((f) => f.name), containsAll(['Adresse', 'Ville', 'Pays']));
    for (final language in ['fr', 'es', 'it', 'de', 'pt', 'en', 'unknown']) {
      final card = withCardBillingFields(defaultFieldsForKind('card'), language);
      expect(card.where((f) => isCardBillingSection(f.section)).length, 6);
      expect(withCardBillingFields(card, 'fr').length, card.length);
    }
  });

  test('API keys and tokens can be added to any item and stay masked', () {
    expect(fieldChoicesFor('fr').singleWhere((c) => c.name == 'Clé API ou jeton').kind, 'password');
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
