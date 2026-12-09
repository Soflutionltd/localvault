import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/src/rust/frb_generated.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  testWidgets('Rust password generator works via FFI', (WidgetTester tester) async {
    final password = await generatePassword(
      length: BigInt.from(24),
      digits: true,
      symbols: true,
    );
    expect(password.length, 24);
  });
}
