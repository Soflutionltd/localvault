import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/gate_screen.dart';
import 'package:mobile/screens/home_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/frb_generated.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:mobile/theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  try {
    await identifyThisDevice();
  } catch (_) {
    // Keychain locked for now (launch in the background): asked again before opening a vault.
  }
  final vaultPath = await BiometricStore.defaultVaultPath();
  runApp(LocalVaultApp(vaultPath: vaultPath));
}

class LocalVaultApp extends StatefulWidget {
  final String vaultPath;

  const LocalVaultApp({super.key, required this.vaultPath});

  @override
  State<LocalVaultApp> createState() => _LocalVaultAppState();
}

class _LocalVaultAppState extends State<LocalVaultApp> {
  bool _unlocked = false;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      key: ValueKey(_unlocked),
      title: 'LocalVault',
      debugShowCheckedModeBanner: false,
      theme: LocalVaultTheme.light(),
      darkTheme: LocalVaultTheme.dark(),
      themeMode: ThemeMode.system,
      home: _unlocked
          ? HomeScreen(onLocked: () => setState(() => _unlocked = false))
          : GateScreen(
              vaultPath: widget.vaultPath,
              onUnlocked: () => setState(() => _unlocked = true),
            ),
    );
  }
}
