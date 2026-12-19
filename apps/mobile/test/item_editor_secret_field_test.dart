import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_editor_screen.dart';

void main() {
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
