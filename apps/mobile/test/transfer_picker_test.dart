import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/transfer_key.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/transfer_picker.dart';

void main() {
  const credential = {
    'type': 'passkey',
    'credentialId': 'ZGVtbw',
    'rpId': 'registry.example',
    'userName': 'demo',
    'userHandle': 'aGFuZGxl',
    'key': 'a2V5',
  };
  final payload = jsonEncode({
    'accounts': [
      {
        'items': [
          {
            'creationAt': 1234567890,
            'credentials': [
              {
                'type': 'basic-auth',
                'password': {'value': 'not-selected'},
              },
              {'type': 'totp', 'secret': 'not-selected'},
              credential,
              {...credential, 'rpId': 'other.example'},
            ],
          },
        ],
      },
    ],
  });
  const vault = MobileVault(
    id: 'team',
    name: 'Team',
    iconSlug: '',
    canManage: true,
    kind: 'shared',
    role: 'owner',
    itemCount: 1,
  );

  test('single transfer excludes passwords, TOTP and other passkeys', () {
    final keys = TransferKey.read(payload);
    expect(keys.length, 2);
    final selected = keys.first.selectedPayload(vaultId: vault.id);
    expect(jsonDecode(selected)['selectedVaultId'], vault.id);
    expect(selected, isNot(contains('not-selected')));
    expect(selected, isNot(contains('other.example')));
    final item = jsonDecode(selected)['items'].single;
    expect(item['credentials'], [credential]);
    expect(item['creationAt'], 1234567890);
    expect(
      () => TransferKey.read(payload.replaceFirst('a2V5', '')),
      throwsFormatException,
    );
  });

  testWidgets(
    'a single passkey requires an explicit vault, cancellation returns nothing',
    (tester) async {
      TransferSelection? chosen;
      bool closed = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder: (context) => TextButton(
                onPressed: () async {
                  chosen = await chooseTransfer(
                    context,
                    TransferKey.read(payload),
                    'Demo',
                    [vault],
                  );
                  closed = true;
                },
                child: const Text('Start'),
              ),
            ),
          ),
        ),
      );
      Future<void> tap(String label) async {
        await tester.tap(find.text(label));
        await tester.pumpAndSettle();
      }

      await tap('Start');
      expect(find.text('registry.example'), findsOneWidget);
      expect(find.textContaining('not-selected'), findsNothing);
      await tap('registry.example');
      expect(closed, isFalse);
      await tap('Cancel');
      expect(chosen, isNull);
      expect(closed, isTrue);
      await tap('Start');
      await tap('registry.example');
      await tap('Team');
      expect(chosen?.target, 'team');
      expect(chosen?.key?.site, 'registry.example');
    },
  );

  testWidgets('French password import uses full pages on a small iPhone', (
    tester,
  ) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(320, 568);
    tester.platformDispatcher.localeTestValue = const Locale('fr');
    tester.platformDispatcher.textScaleFactorTestValue = 1.6;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearAllTestValues);
    TransferSelection? selected;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Builder(
            builder: (context) => TextButton(
              onPressed: () async {
                selected = await chooseTransfer(context, [], 'Demo', [
                  vault,
                ], source: 'Example');
              },
              child: const Text('Start'),
            ),
          ),
        ),
      ),
    );
    Future<void> tap(String label) async {
      final button = find.text(label);
      await tester.ensureVisible(button);
      await tester.pumpAndSettle();
      await tester.tap(button);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.byType(AlertDialog), findsNothing);
      expect(find.text('iCloud Drive'), findsNothing);
    }

    await tap('Start');
    expect(find.textContaining('Depuis Example'), findsOneWidget);
    expect(find.text('Transfert vers Demo'), findsOneWidget);
    await tap('Importer toutes les fiches');
    expect(selected, isNull);
    expect(find.textContaining('Transfert vers Demo'), findsOneWidget);
    await tap('Tout importer');
    expect(selected, isNotNull);
    expect(selected!.key, isNull);
    expect(selected!.target, isNull);
  });

  test('malformed items fail without exposing their content', () {
    expect(
      () => TransferKey.read('{"accounts":[null]}'),
      throwsFormatException,
    );
  });

  testWidgets('a bulk transfer needs a separate confirmation', (tester) async {
    TransferSelection? selected;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Builder(
            builder: (context) => TextButton(
              onPressed: () async {
                selected = await chooseTransfer(
                  context,
                  TransferKey.read(payload),
                  'Demo',
                  [vault],
                );
              },
              child: const Text('Start'),
            ),
          ),
        ),
      ),
    );
    for (final label in ['Start', 'Import all entries', 'Cancel']) {
      await tester.tap(find.text(label));
      await tester.pumpAndSettle();
    }
    expect(selected, isNull);
    expect(find.text('Start'), findsOneWidget);
  });
}
