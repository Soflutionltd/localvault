import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

void main() {
  test('pinned addresses keep distinct keys independent of display order', () {
    const first = MobileCustomField(name: 'Email', kind: 'email', section: '', value: 'a@example.org');
    const second = MobileCustomField(name: 'Email', kind: 'email', section: '', value: 'b@example.org');
    const site = MobileCustomField(name: 'Site', kind: 'url', section: '', value: 'https://example.org');
    final keys = PinnedFieldRef.customKeys([first, site, second]);
    expect(keys.toSet(), hasLength(3));
    expect(keys, isNot(contains('custom:Email')));
    expect(keys[1], 'custom:Site');
    expect(keys.join(), isNot(contains('example.org')));
    expect(PinnedFieldRef.customKeys([first, second, site]).indexOf(keys[2]), 1);
    expect(PinnedFieldRef.customKeys([first]), isNot(contains(keys[2])));
  });

  test('only root email and website fields join the login block', () {
    expect(itemFieldSlot('email', 'Personal', ''), ItemFieldSlot.email);
    expect(itemFieldSlot('text', ' E-mail ', ''), ItemFieldSlot.email);
    expect(itemFieldSlot('url', 'Account', ''), ItemFieldSlot.website);
    expect(itemFieldSlot('security', 'Email', ''), ItemFieldSlot.other);
    expect(itemFieldSlot('email', 'Email', 'Contact'), ItemFieldSlot.other);
  });

  testWidgets('a late email precedes the existing login without changing it', (tester) async {
    tester.binding.platformDispatcher.localeTestValue = const Locale('fr');
    addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
    tester.view.physicalSize = const Size(1200, 4000);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(const MaterialApp(home: ItemEditorScreen(vaults: [], initialVaultId: '')));
    Finder input(String label) => find.byWidgetPredicate(
      (widget) => widget is TextField && widget.decoration?.labelText == label,
    );
    final username = input('Identifiant / E-mail');
    await tester.enterText(username, '00042');
    await tester.tap(find.text('Ajouter un champ'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('E-mail'));
    await tester.pumpAndSettle();
    final email = input('Valeur');
    final password = input('Mot de passe');
    expect(tester.widget<TextField>(username).controller!.text, '00042');
    expect(tester.widget<TextField>(email).keyboardType, TextInputType.emailAddress);
    expect(tester.getTopLeft(email).dy, lessThan(tester.getTopLeft(username).dy));
    expect(tester.getTopLeft(username).dy, lessThan(tester.getTopLeft(password).dy));
    expect(tester.getTopLeft(password).dy, lessThan(tester.getTopLeft(input('Site web (URL)')).dy));
  });

  testWidgets('a custom identifier can be added without a separate section', (tester) async {
    tester.binding.platformDispatcher.localeTestValue = const Locale('en');
    addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
    tester.view.physicalSize = const Size(1170, 2532);
    tester.view.devicePixelRatio = 3;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(const MaterialApp(home: ItemEditorScreen(vaults: [], initialVaultId: '')));
    await tester.ensureVisible(find.text('Add field'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Add field'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('D-U-N-S'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('D-U-N-S'));
    await tester.pumpAndSettle();
    expect(find.text('D-U-N-S'), findsOneWidget);
    final input = find.byWidgetPredicate((w) => w is TextField && w.decoration?.labelText == 'Value');
    await tester.enterText(input, '001234567');
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(input).controller!.text, '001234567');
    expect(tester.takeException(), isNull);
  });

  test('editing a field preserves secondary websites', () {
    const sites = ['https://example.org', 'https://login.example.org', 'https://example.org/account'];
    expect(editedItemUrls(sites.first, sites), sites);
    expect(editedItemUrls('', sites), sites.skip(1));
    expect(editedItemUrls(sites[1], sites), sites.skip(1));
    expect(editedItemUrls(' https://example.net ', sites), ['https://example.net', ...sites.skip(1)]);
  });

  test('a wallet with a missing field still uses wallet credentials', () {
    final wallet = kItemTemplates.firstWhere((template) => template.id == 'crypto_wallet');
    expect(isBankAccount(wallet.kind, wallet.defaultFields.skip(1).map((field) => field.name)), isFalse);
  });

  for (final language in ['en', 'fr']) {
    testWidgets('bank credentials preserve leading zeros in $language', (tester) async {
      tester.binding.platformDispatcher.localeTestValue = Locale(language);
      addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
      tester.view.physicalSize = const Size(1170, 2532);
      tester.view.devicePixelRatio = 3;
      addTearDown(tester.view.reset);
      final template = kItemTemplates.firstWhere((item) => item.id == 'bank');
      await tester.pumpWidget(MaterialApp(
        home: ItemEditorScreen(vaults: const [], initialVaultId: '', initialTemplate: template),
      ));
      Finder field(String label) => find.byWidgetPredicate(
        (widget) => widget is TextField && widget.decoration?.labelText == label,
      );
      final user = field(language == 'fr' ? 'Identifiant client' : 'Customer ID');
      final code = field(language == 'fr' ? 'Code secret' : 'Access code');
      expect(tester.widget<TextField>(user).keyboardType, TextInputType.number);
      expect(tester.widget<TextField>(code).keyboardType, TextInputType.number);
      expect(tester.widget<TextField>(code).obscureText, isTrue);
      expect(tester.widget<TextField>(code).enableSuggestions, isFalse);
      await tester.enterText(user, '001234567');
      await tester.enterText(code, '001234');
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(user).controller!.text, '001234567');
      expect(tester.widget<TextField>(code).controller!.text, '001234');
      expect(find.byTooltip('Générateur de mot de passe'), findsNothing);
      expect(find.text('Identifiant / E-mail'), findsNothing);
    });
  }

  testWidgets('an added API key is hidden until the user asks to see it', (tester) async {
    tester.binding.platformDispatcher.localeTestValue = const Locale('fr');
    addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
    tester.view.physicalSize = const Size(1200, 4000);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(const MaterialApp(home: ItemEditorScreen(vaults: [], initialVaultId: '')));

    await tester.tap(find.text('Ajouter un champ'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Clé API ou jeton'));
    await tester.pumpAndSettle();

    TextField secretField() => tester.widget<TextField>(
          find.byWidgetPredicate((w) => w is TextField && w.decoration?.labelText == 'Valeur secrète'),
        );
    expect(secretField().obscureText, isTrue);
    expect(secretField().autocorrect, isFalse);

    await tester.tap(find.byTooltip('Afficher'));
    await tester.pump();
    expect(secretField().obscureText, isFalse);
  });
}
