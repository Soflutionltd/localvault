import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/demo_vault_screen.dart';
import 'package:mobile/theme.dart';
import 'package:mobile/widgets/vault_item_tile.dart';

void main() {
  Future<void> tap(WidgetTester tester, Finder target) async {
    await tester.ensureVisible(target);
    await tester.tap(target);
    await tester.pumpAndSettle();
  }

  Future<void> start(WidgetTester tester, {String language = 'en'}) async {
    tester.platformDispatcher.localeTestValue = Locale(language);
    addTearDown(tester.platformDispatcher.clearLocaleTestValue);
    await tester.pumpWidget(
      MaterialApp(
        theme: LocalVaultTheme.light(),
        home: Builder(
          builder: (context) => Scaffold(
            body: TextButton(
              onPressed: () =>
                  Navigator.of(context)
                      .push<void>(MaterialPageRoute(builder: (_) => const DemoVaultScreen())),
              child: const Text('Enter'),
            ),
          ),
        ),
      ),
    );
    await tap(tester, find.text('Enter'));
  }

  // No Rust initialization or platform storage. The demo must work before authentication.
  testWidgets('a demo session is searchable, editable and forgotten on exit', (tester) async {
    await start(tester);
    expect(find.byType(VaultItemTile), findsNWidgets(4));
    await tap(tester, find.byTooltip('Favorites only'));
    expect(find.byType(VaultItemTile), findsOneWidget);
    await tap(tester, find.text('Nova Mail'));
    final password = find.byType(TextField).last;
    expect(tester.widget<TextField>(password).obscureText, isTrue);
    await tap(tester, find.byTooltip('Show password'));
    expect(tester.widget<TextField>(password).obscureText, isFalse);
    await tester.enterText(find.byType(TextField).first, 'Edited login');
    await tap(tester, find.text('Save in demo'));
    expect(find.text('Edited login'), findsOneWidget);
    await tap(tester, find.byTooltip('Favorites only'));
    await tester.enterText(find.byType(TextField), 'edited');
    await tester.pumpAndSettle();
    expect(find.byType(VaultItemTile), findsOneWidget);
    await tap(tester, find.byTooltip('Exit demo'));
    await tap(tester, find.text('Enter'));
    expect(find.text('Edited login'), findsNothing);
    expect(find.text('Nova Mail'), findsOneWidget);
  });

  testWidgets('a new sample requires an explicit password choice', (tester) async {
    await start(tester);
    await tap(tester, find.byTooltip('Add a login'));
    final fields = find.byType(TextField);
    expect(tester.widget<TextField>(fields.last).controller!.text.isEmpty, isTrue);
    await tester.enterText(fields.first, 'Test login');
    await tester.enterText(fields.at(1), 'test@example.org');
    await tap(tester, find.text('Save in demo'));
    expect(find.text('Required'), findsOneWidget);
    await tap(tester, find.text('Generate password'));
    expect(tester.widget<TextField>(fields.last).controller!.text.isNotEmpty, isTrue);
    await tap(tester, find.text('Save in demo'));
    expect(find.text('Test login'), findsOneWidget);
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pumpAndSettle();
    await tap(tester, find.text('Enter'));
    expect(find.text('Test login'), findsNothing);
  });

  testWidgets('French sample card and identity have no real account actions', (tester) async {
    await start(tester, language: 'fr');
    await tap(tester, find.text('Carte de voyage'));
    expect(find.text('Titulaire'), findsOneWidget);
    expect(find.byType(TextFormField), findsNothing);
    await tap(tester, find.byTooltip('Favori'));
    await tap(tester, find.text('Enregistrer dans la démo'));
    await tap(tester, find.text('Alex Rivers'));
    expect(find.text('Prénom'), findsOneWidget);
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tap(tester, find.byTooltip('Favoris uniquement'));
    expect(find.byType(VaultItemTile), findsNWidgets(2));
    await tap(tester, find.byTooltip('Quitter la démo'));
    expect(find.text('Enter'), findsOneWidget);
  });
}
