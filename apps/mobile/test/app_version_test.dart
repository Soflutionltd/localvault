import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/screens/settings_screen.dart';

void main() {
  test('About displays the version and build injected by Flutter', () {
    const version = String.fromEnvironment('FLUTTER_BUILD_NAME');
    const build = String.fromEnvironment('FLUTTER_BUILD_NUMBER');
    expect(version, isNotEmpty);
    expect(int.parse(build), isPositive);
    expect(appVersionLabel, '$version ($build)');
  });
}
