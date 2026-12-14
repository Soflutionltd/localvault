import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/card_network_badge.dart';

const _fallbackKey = Key('generic-icon');

Future<void> _pumpBadge(WidgetTester tester, String network, {double size = 40}) {
  return tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: Center(
          child: CardNetworkBadge(
            network: network,
            size: size,
            fallback: const Icon(Icons.credit_card, key: _fallbackKey),
          ),
        ),
      ),
    ),
  );
}

void main() {
  const labels = {
    'visa': 'Visa',
    'mastercard': 'Mastercard',
    'amex': 'American Express',
    'discover': 'Discover',
    'diners': 'Diners Club',
    'jcb': 'JCB',
    'unionpay': 'UnionPay',
    'maestro': 'Maestro',
  };

  for (final MapEntry(key: network, value: label) in labels.entries) {
    testWidgets('draws the $network badge at the size of the icon it replaces', (tester) async {
      await _pumpBadge(tester, network);

      expect(tester.takeException(), isNull);
      expect(find.byKey(_fallbackKey), findsNothing);
      expect(find.bySemanticsLabel(label), findsOneWidget);
      expect(tester.getSize(find.byType(CardNetworkBadge)), const Size.square(40));
    });
  }

  testWidgets('word marks keep their text inside a small badge', (tester) async {
    for (final (network, word) in [('visa', 'VISA'), ('discover', 'DISCOVER'), ('unionpay', 'UnionPay')]) {
      await _pumpBadge(tester, network, size: 34);

      expect(tester.takeException(), isNull);
      final badge = tester.getRect(find.byType(CardNetworkBadge));
      final text = tester.getRect(find.text(word));
      expect(badge.contains(text.topLeft) && badge.contains(text.bottomRight), isTrue, reason: network);
    }
  });

  testWidgets('mastercard and maestro are drawn as circles, without text', (tester) async {
    for (final network in ['mastercard', 'maestro']) {
      await _pumpBadge(tester, network);

      expect(find.descendant(of: find.byType(CardNetworkBadge), matching: find.byType(Text)), findsNothing);
      expect(find.descendant(of: find.byType(CardNetworkBadge), matching: find.byType(CustomPaint)), findsOneWidget);
    }
  });

  testWidgets('an unknown network falls back to the generic icon', (tester) async {
    for (final network in ['', 'unknown-network']) {
      await _pumpBadge(tester, network);

      expect(find.byKey(_fallbackKey), findsOneWidget, reason: '"$network"');
    }
  });
}
