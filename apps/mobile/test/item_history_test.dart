import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/item_history.dart';
import 'package:mobile/widgets/activity_labels.dart';

void main() {
  testWidgets('agent descriptions differentiate attachments and secrets', (
    tester,
  ) async {
    for (final entry in {
      'file read by an agent': 'Attachment read',
      'file “Example” read by an agent': 'Attachment read',
      'file attached by an agent': 'Attachment added',
      'password read by an agent': 'Password read',
      'field read by an agent': 'Field read',
    }.entries) {
      expect(activityName('agent', entry.key), 'AI agent · ${entry.value}');
    }
  });
  testWidgets('a large history has a bounded height and scrolls separately', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ItemHistory(
              historyJson: '[]',
              usageJson: jsonEncode(
                List.generate(500, (i) => [1800000000000 - i, 'field_copy']),
              ),
            ),
          ),
        ),
      ),
    );
    expect(find.byType(ListView), findsNothing);
    await tester.tap(find.text('View history'));
    await tester.pumpAndSettle();
    expect(
      tester.getSize(find.byType(ListView)).height,
      lessThanOrEqualTo(280),
    );
    await tester.drag(find.byType(ListView), const Offset(0, -400));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Hide history'), findsOneWidget);
  });
  testWidgets('usage remains separate from edits and autofill is not a login', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: ItemHistory(
            historyJson: '[]',
            usageJson:
                '[[1800000000000,"field_copy"],[1799999999999,"browser_fill"]]',
          ),
        ),
      ),
    );
    expect(find.textContaining('App · Field copied'), findsOneWidget);
    expect(find.textContaining('Credentials supplied'), findsNothing);
    await tester.tap(find.text('View history'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('Browser · Credentials supplied for autofill'),
      findsOneWidget,
    );
  });
  testWidgets(
    'a small detail view labels the signer and expands every version',
    (tester) async {
      final versions = ['archived', 'password_changed', 'created']
          .map(
            (action) => {
              'timestamp_ms': 1800000000000,
              'action': action,
              'own_account': action != 'created',
              'member': 'Example',
              'origin': action == 'created' ? 'agent' : 'desktop',
              'platform': 'mac',
            },
          )
          .toList();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: SizedBox(
                width: 280,
                child: ItemHistory(historyJson: jsonEncode(versions)),
              ),
            ),
          ),
        ),
      );
      expect(
        find.textContaining('Example · MCP agent · macOS'),
        findsOneWidget,
      );
      expect(find.text('Password changed'), findsNothing);
      await tester.tap(find.text('View history'));
      await tester.pumpAndSettle();
      expect(find.text('Password changed'), findsOneWidget);
      await tester.tap(find.text('Hide history'));
      await tester.pumpAndSettle();
      expect(find.text('Password changed'), findsNothing);
    },
  );
  testWidgets(
    'a single recovered event stays readable with an out-of-range clock',
    (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ItemHistory(
              historyJson: jsonEncode([
                {
                  'timestamp_ms': 8640000000000001,
                  'action': 'password_changed',
                  'origin': 'mobile',
                  'own_account': true,
                },
              ]),
            ),
          ),
        ),
      );
      expect(find.text('Unknown date'), findsOneWidget);
      await tester.tap(find.text('View history'));
      await tester.pumpAndSettle();
      expect(find.text('Password changed'), findsOneWidget);
    },
  );
}
