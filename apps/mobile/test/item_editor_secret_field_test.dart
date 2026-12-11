import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/item_editor_screen.dart';

void main() {
  testWidgets('an added API key is hidden until the user asks to see it', (tester) async {
    tester.view.physicalSize = const Size(1200, 4000);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(const MaterialApp(home: ItemEditorScreen(vaults: [], initialVaultId: '')));

    await tester.tap(find.text('Ajouter un champ'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Clé API ou jeton'));
    await tester.pumpAndSettle();

    TextField secretField() => tester.widget<TextField>(
          find.byWidgetPredicate((w) => w is TextField && w.decoration?.labelText == 'Valeur secrète'),
        );
    expect(secretField().obscureText, isTrue);
    expect(secretField().autocorrect, isFalse);

    await tester.tap(find.byTooltip('Afficher'));
    await tester.pump();
    expect(secretField().obscureText, isFalse);
  });
}
