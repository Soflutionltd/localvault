import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/vault_art.dart';
import 'package:mobile/widgets/vault_icon.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  testWidgets(
    'vault icon errors respect the language and preserve unrelated errors',
    (tester) async {
      final platform = tester.binding.platformDispatcher;
      addTearDown(platform.clearLocaleTestValue);
      platform.localeTestValue = const Locale('fr');
      expect(vaultIconError('Invalid vault icon'), 'Icône de coffre invalide');
      expect(vaultIconError('Vault unavailable'), 'Coffre indisponible');
      expect(vaultIconError('Other'), 'Other');
      platform.localeTestValue = const Locale('en');
      expect(vaultIconError('Vault unavailable'), 'Vault unavailable');
    },
  );

  test('every selectable vault icon ships with the app', () async {
    expect(vaultArtwork.toSet().length, vaultArtwork.length);
    expect(vaultArtwork, containsAll(['shield', 'rocket', 'lotus']));
    for (final slug in vaultArtwork) {
      final bytes = await rootBundle.load('assets/vaults/$slug.webp');
      expect(
        String.fromCharCodes(
          bytes.buffer.asUint8List(bytes.offsetInBytes + 8, 4),
        ),
        'WEBP',
      );
    }
  });

  testWidgets('a vault choice uses the same artwork as the list', (
    tester,
  ) async {
    var selected = 'shield';
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: VaultIconPicker(
              selected: selected,
              onSelected: (slug) => selected = slug,
            ),
          ),
        ),
      ),
    );
    final rocket = find.image(const AssetImage('assets/vaults/rocket.webp'));
    await tester.ensureVisible(rocket);
    await tester.pumpAndSettle();
    await tester.tap(rocket);
    expect(selected, 'rocket');
    await tester.pumpWidget(MaterialApp(home: VaultIcon(selected, size: 32)));
    await tester.pumpAndSettle();
    expect(rocket, findsOneWidget);
  });
}
