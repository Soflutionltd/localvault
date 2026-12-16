import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/privacy_policy_tile.dart';

void main() {
  testWidgets('Only a tap opens the public policy', (tester) async {
    final requests = <Uri>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: PrivacyPolicyTile(
            open: (uri) async {
              requests.add(uri);
              return true;
            },
          ),
        ),
      ),
    );
    expect(requests, isEmpty);
    await tester.tap(find.text('Privacy policy'));
    await tester.pumpAndSettle();
    expect(
      requests.single.toString(),
      'https://github.com/Soflutionltd/localvault/blob/main/PRIVACY.md',
    );
  });

  testWidgets('French feedback when the system refuses to open the policy', (
    tester,
  ) async {
    tester.platformDispatcher.localeTestValue = const Locale('fr');
    addTearDown(tester.platformDispatcher.clearLocaleTestValue);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: PrivacyPolicyTile(
            open: (_) async => throw PlatformException(code: 'no_browser'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Politique de confidentialité'));
    await tester.pumpAndSettle();
    expect(
      find.text('Impossible d’ouvrir la politique de confidentialité.'),
      findsOneWidget,
    );
  });
}
