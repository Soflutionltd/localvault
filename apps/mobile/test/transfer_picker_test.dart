import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/transfer_key.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/transfer_picker.dart';
import 'package:mobile/widgets/transfer_page.dart';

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
  final preview = MobileTransferPreview(
    passkeysCount: BigInt.two,
    passwordsCount: BigInt.from(248),
    totalItems: BigInt.from(251),
    collections: const ['Team', 'Studio'],
    routes: [
      MobileTransferRoute(
        source: 'Team',
        entries: BigInt.from(69),
        action: MobileTransferAction.existing,
        vaultId: 'team',
      ),
      MobileTransferRoute(
        source: 'Studio',
        entries: BigInt.from(82),
        action: MobileTransferAction.create,
      ),
      MobileTransferRoute(
        entries: BigInt.from(100),
        action: MobileTransferAction.personal,
      ),
    ],
  );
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
                    preview: preview,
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
      expect(find.text('Passkeys received'), findsOneWidget);
      await tap('Choose one passkey');
      expect(find.text('registry.example'), findsOneWidget);
      expect(find.textContaining('not-selected'), findsNothing);
      await tap('registry.example');
      expect(closed, isFalse);
      await tester.tap(find.byTooltip('Back'));
      await tester.pumpAndSettle();
      expect(find.text('registry.example'), findsOneWidget);
      await tester.tap(find.byTooltip('Back'));
      await tester.pumpAndSettle();
      expect(find.text('Choose one passkey'), findsOneWidget);
      expect(closed, isFalse);
      await tap('Choose one passkey');
      await tap('registry.example');
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('registry.example'), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('Choose one passkey'), findsOneWidget);
      expect(closed, isFalse);
      await tap('Choose one passkey');
      await tap('registry.example');
      await tap('Cancel');
      expect(chosen, isNull);
      expect(closed, isTrue);
      await tap('Start');
      await tap('Choose one passkey');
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
                selected = await chooseTransfer(
                  context,
                  [],
                  'Demo',
                  [vault],
                  preview: preview,
                  source: 'Example',
                );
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
    expect(find.text('248'), findsOneWidget);
    expect(find.text('Mots de passe détectés'), findsOneWidget);
    expect(find.text('Clés d’accès reçues'), findsOneWidget);
    expect(find.textContaining('Depuis Example'), findsOneWidget);
    expect(find.text('Transfert vers Demo'), findsOneWidget);
    await tap('Vérifier les coffres');
    expect(selected, isNull);
    expect(find.textContaining('Transfert vers Demo'), findsOneWidget);
    expect(find.text('248'), findsNothing);
    expect(find.text('Mots de passe détectés'), findsNothing);
    expect(find.text('Sans coffre source (100)'), findsOneWidget);
    expect(find.text('Personnel'), findsOneWidget);
    expect(find.text('Créer sans invitation'), findsOneWidget);
    expect(find.text('Team (69)'), findsOneWidget);
    expect(find.text('Studio (82)'), findsOneWidget);
    await tester.tap(find.byTooltip('Précédent'));
    await tester.pumpAndSettle();
    expect(selected, isNull);
    expect(find.text('Tout importer'), findsNothing);
    expect(find.text('248'), findsOneWidget);
    await tap('Vérifier les coffres');
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(selected, isNull);
    await tap('Vérifier les coffres');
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

  testWidgets('review explains private fallback and unavailable vaults', (
    tester,
  ) async {
    final restricted = MobileTransferPreview(
      passkeysCount: BigInt.zero,
      passwordsCount: BigInt.two,
      totalItems: BigInt.two,
      collections: const ['Team', 'Studio'],
      routes: [
        MobileTransferRoute(
          source: 'Team',
          entries: BigInt.one,
          action: MobileTransferAction.restricted,
        ),
        MobileTransferRoute(
          source: 'Studio',
          entries: BigInt.one,
          action: MobileTransferAction.personal,
        ),
      ],
    );
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Builder(
            builder: (context) => TextButton(
              onPressed: () =>
                  chooseTransfer(context, [], 'Demo', [], preview: restricted),
              child: const Text('Start'),
            ),
          ),
        ),
      ),
    );
    for (final label in ['Start', 'Review vaults']) {
      if (label == 'Review vaults') {
        expect(find.textContaining('contains no passkeys'), findsOneWidget);
        await tester.ensureVisible(find.text(label));
        await tester.pumpAndSettle();
      }
      await tester.tap(find.text(label));
      await tester.pumpAndSettle();
    }
    expect(find.text('Personal'), findsOneWidget);
    expect(
      find.textContaining('could be shared automatically'),
      findsOneWidget,
    );
    expect(find.textContaining('restricted access'), findsOneWidget);
    expect(find.text('Import all'), findsNothing);
    expect(find.text('Import'), findsOneWidget);
    expect(tester.takeException(), isNull);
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
                  preview: preview,
                );
              },
              child: const Text('Start'),
            ),
          ),
        ),
      ),
    );
    for (final label in ['Start', 'Review vaults', 'Cancel']) {
      await tester.ensureVisible(find.text(label));
      await tester.pumpAndSettle();
      await tester.tap(find.text(label));
      await tester.pumpAndSettle();
    }
    expect(selected, isNull);
    expect(find.text('Start'), findsOneWidget);
  });

  testWidgets(
    'results keep details and backup optional and disclose pending sync',
    (tester) async {
      tester.platformDispatcher.localeTestValue = const Locale('fr');
      addTearDown(tester.platformDispatcher.clearAllTestValues);
      var saves = 0;
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: TransferResultPage(
            count: BigInt.one,
            caption: passwordCount(BigInt.one, added: true),
            details: const [
              TransferRow(
                Icons.timer_outlined,
                'Codes 2FA ajoutés',
                value: '3',
              ),
            ],
            sync: Future.value(false),
            onBackup: () async {
              saves++;
              return 'Copie chiffrée enregistrée';
            },
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Mot de passe importé'), findsOneWidget);
      expect(find.textContaining('Synchronisation en attente'), findsOneWidget);
      expect(find.byType(AlertDialog), findsNothing);
      expect(find.byType(SnackBar), findsNothing);
      expect(find.text('Codes 2FA ajoutés'), findsNothing);
      expect(saves, 0);
      await tester.tap(find.text('Voir le détail'));
      await tester.pumpAndSettle();
      expect(find.text('Codes 2FA ajoutés'), findsOneWidget);
      expect(find.text('3'), findsOneWidget);
      final backup = find.text('Configurer la sauvegarde');
      await tester.ensureVisible(backup);
      await tester.pumpAndSettle();
      await tester.tap(backup);
      await tester.pumpAndSettle();
      expect(saves, 1);
      expect(backup, findsNothing);
      expect(find.text('Copie chiffrée enregistrée'), findsOneWidget);
      await tester.tap(find.byTooltip('Précédent'));
      await tester.pumpAndSettle();
      expect(find.text('Voir le détail'), findsOneWidget);
      expect(find.text('Copie chiffrée enregistrée'), findsOneWidget);
      expect(saves, 1);
    },
  );
  testWidgets(
    'a read-only report can return from long details without replaying the import',
    (tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(320, 568);
      tester.platformDispatcher.localeTestValue = const Locale('fr');
      addTearDown(tester.view.reset);
      addTearDown(tester.platformDispatcher.clearAllTestValues);
      await tester.pumpWidget(
        MaterialApp(
          home: TransferResultPage(
            count: BigInt.zero,
            caption: transferEntries(BigInt.zero, added: true),
            note: '907 fiches à vérifier',
            details: [
              const TransferRow(
                Icons.password,
                'Mots de passe détectés',
                value: '1035',
              ),
              for (int i = 0; i < 10; i++)
                TransferRow(Icons.info_outline, 'Test $i', value: '0'),
              const TransferRow(
                Icons.info_outline,
                'Fiches à vérifier',
                value: '907',
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Aucune fiche créée ou modifiée'), findsOneWidget);
      for (final systemBack in [false, true]) {
        final details = find.text('Voir le détail');
        await tester.ensureVisible(details);
        await tester.pumpAndSettle();
        await tester.tap(details);
        await tester.pumpAndSettle();
        expect(find.text('1035'), findsOneWidget);
        await tester.ensureVisible(find.text('907'));
        await tester.pumpAndSettle();
        expect(find.text('907').hitTestable(), findsOneWidget);
        expect(find.byTooltip('Précédent').hitTestable(), findsOneWidget);
        if (systemBack) {
          await tester.binding.handlePopRoute();
        } else {
          await tester.tap(find.byTooltip('Précédent'));
        }
        await tester.pumpAndSettle();
        expect(find.text('Import terminé'), findsOneWidget);
        expect(find.text('Tout importer'), findsNothing);
        expect(find.text('Terminer'), findsOneWidget);
        expect(tester.takeException(), isNull);
      }
    },
  );
}
