import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/backup_setup_page.dart';
import 'package:mobile/theme.dart';

void main() {
  for (final available in [true, false]) {
    testWidgets(
      'French setup fits a narrow screen, iCloud available: $available',
      (tester) async {
        tester.view.devicePixelRatio = 1;
        tester.view.physicalSize = const Size(320, 568);
        tester.platformDispatcher.localeTestValue = const Locale('fr');
        tester.platformDispatcher.textScaleFactorTestValue = 1.8;
        addTearDown(tester.view.reset);
        addTearDown(tester.platformDispatcher.clearAllTestValues);
        final choices = <BackupChoice>[];
        await tester.pumpWidget(
          MaterialApp(
            theme: LocalVaultTheme.light(),
            home: BackupSetupPage(
              icloudAvailable: Future.value(available),
              choose: (choice) async {
                choices.add(choice);
                return false;
              },
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(AlertDialog), findsNothing);
        expect(
          find.text('iCloud Drive'),
          available ? findsOneWidget : findsNothing,
        );
        expect(choices, isEmpty);
        for (final label in [
          'Enregistrer une copie',
          if (available) 'iCloud Drive',
          'Plus tard',
        ]) {
          final finder = find.text(label);
          await tester.ensureVisible(finder);
          await tester.pumpAndSettle();
          await tester.tap(finder);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
        }
        expect(choices, [
          BackupChoice.files,
          if (available) BackupChoice.icloud,
          BackupChoice.later,
        ]);
      },
    );
  }

  testWidgets(
    'Files works while iCloud is pending, cancellation stays on the page',
    (tester) async {
      final probe = Completer<bool>();
      final picking = Completer<bool>();
      var exports = 0;
      await tester.pumpWidget(
        MaterialApp(
          theme: LocalVaultTheme.dark(),
          home: BackupSetupPage(
            icloudAvailable: probe.future,
            choose: (choice) {
              expect(choice, BackupChoice.files);
              exports++;
              return picking.future;
            },
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('iCloud Drive'), findsNothing);
      await tester.tap(find.text('Save a copy'));
      await tester.pump();
      await tester.tap(find.text('Save a copy'));
      expect(exports, 1);
      picking.complete(false);
      probe.complete(true);
      await tester.pumpAndSettle();
      expect(find.text('iCloud Drive'), findsOneWidget);
      expect(find.text('Not now'), findsOneWidget);
      expect(exports, 1);
    },
  );
}
