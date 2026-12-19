import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/new_device_code.dart';

void main() {
  for (final french in [false, true]) {
    final language = french ? 'fr' : 'en';
    testWidgets('A spaced code keeps all six digits in $language', (
      tester,
    ) async {
      tester.platformDispatcher.localeTestValue = Locale(language);
      addTearDown(tester.platformDispatcher.clearLocaleTestValue);
      String? entered;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder: (context) => TextButton(
                onPressed: () async {
                  await verifyDeviceCode(context, (code) async {
                    if (code == '000000') {
                      throw StateError('Code 2FA incorrect ou déjà utilisé.');
                    }
                    entered = code;
                  });
                },
                child: const Text('Start'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Start'));
      await tester.pumpAndSettle();
      expect(
        find.text(french ? 'Code à 6 chiffres' : '6-digit code'),
        findsOneWidget,
      );
      expect(find.byType(AlertDialog), findsNothing);
      final page = tester.state(find.byType(NewDeviceCodePage));
      await tester.enterText(find.byType(TextField), '000000');
      await tester.pumpAndSettle();
      expect(
        find.textContaining(french ? 'prochain code' : 'next code'),
        findsOneWidget,
      );
      expect(tester.state(find.byType(NewDeviceCodePage)), same(page));
      await tester.enterText(find.byType(TextField), '012 34');
      await tester.pump();
      expect(entered, isNull);
      await tester.enterText(find.byType(TextField), '012 345');
      await tester.pumpAndSettle();
      expect(find.byType(NewDeviceCodePage), findsNothing);
      expect(entered, '012345');
    });
    testWidgets('Unlock errors keep their meaning in $language', (
      tester,
    ) async {
      tester.platformDispatcher.localeTestValue = Locale(language);
      addTearDown(tester.platformDispatcher.clearLocaleTestValue);
      final canceled = french ? 'Ouverture annulée.' : 'Unlock canceled.';
      expect(deviceUnlockError(StateError(canceled)), canceled);
      expect(
        deviceUnlockError('AnyhowException(mot de passe incorrect)'),
        french ? 'Mot de passe incorrect.' : 'Incorrect password.',
      );
      expect(
        deviceUnlockError("Trop d'essais. Réessayez dans 15 minutes."),
        french
            ? "Trop d'essais. Réessayez dans 15 minutes."
            : 'Too many attempts. Try again in 15 minutes.',
      );
      expect(
        deviceUnlockError('Code 2FA incorrect ou déjà utilisé.'),
        contains(french ? 'prochain code' : 'next code'),
      );
    });
  }
}
