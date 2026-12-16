import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/item_history.dart';

void main() {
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
