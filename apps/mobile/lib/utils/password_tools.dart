import 'dart:math';

import 'package:material_ui/material_ui.dart';

class PasswordStrengthInfo {
  /// 0 = empty, 1 = Faible, 2 = Moyen, 3 = Bon, 4 = Excellent
  final int score;
  final String label;
  final Color color;
  final double progress;

  const PasswordStrengthInfo({
    required this.score,
    required this.label,
    required this.color,
    required this.progress,
  });
}

/// Evaluates password strength locally in pure Dart for instant UI feedback.
PasswordStrengthInfo evaluatePasswordStrength(String password) {
  if (password.isEmpty) {
    return const PasswordStrengthInfo(
      score: 0,
      label: '',
      color: Color(0xFF94A3B8),
      progress: 0.0,
    );
  }

  final hasLower = RegExp(r'[a-z]').hasMatch(password);
  final hasUpper = RegExp(r'[A-Z]').hasMatch(password);
  final hasDigit = RegExp(r'\d').hasMatch(password);
  final hasSymbol = RegExp(r'[^A-Za-z0-9]').hasMatch(password);

  var pool = 0;
  if (hasLower) pool += 26;
  if (hasUpper) pool += 26;
  if (hasDigit) pool += 10;
  if (hasSymbol) pool += 32;
  if (pool == 0) pool = 10;

  final uniqueChars = password.split('').toSet().length;
  final diversityRatio = uniqueChars / password.length;
  final rawEntropy = password.length * (log(pool) / ln2);
  final effectiveEntropy = rawEntropy * (0.55 + 0.45 * diversityRatio);

  // Penalize very short passwords or pure repeats.
  if (password.length < 8 || uniqueChars <= 2 || effectiveEntropy < 38) {
    return const PasswordStrengthInfo(
      score: 1,
      label: 'Faible',
      color: Color(0xFFDC2626),
      progress: 0.25,
    );
  }
  if (password.length < 11 || effectiveEntropy < 56) {
    return const PasswordStrengthInfo(
      score: 2,
      label: 'Moyen',
      color: Color(0xFFD97706),
      progress: 0.52,
    );
  }
  if (password.length < 15 || effectiveEntropy < 78) {
    return const PasswordStrengthInfo(
      score: 3,
      label: 'Bon',
      color: Color(0xFF2563EB),
      progress: 0.78,
    );
  }
  return const PasswordStrengthInfo(
    score: 4,
    label: 'Excellent',
    color: Color(0xFF16A34A),
    progress: 1.0,
  );
}

const List<String> _kMemorableWords = [
  'abricot', 'accord', 'acier', 'agate', 'aigle', 'albatros', 'alpage', 'ambre',
  'ancre', 'ardoise', 'argile', 'astrale', 'atelier', 'aurore', 'avalanche', 'azur',
  'balise', 'bambou', 'banquise', 'basalte', 'bastion', 'berceau', 'bisou', 'boussole',
  'braise', 'brise', 'brume', 'cabane', 'cadran', 'calanque', 'canopee', 'capteur',
  'caravelle', 'cascade', 'cedre', 'cerise', 'chalet', 'chene', 'chevree', 'citadelle',
  'clairiere', 'clarte', 'clocher', 'colibri', 'colline', 'comete', 'corail', 'corniche',
  'cosmos', 'coulisse', 'cratere', 'cristal', 'cyclone', 'dauphin', 'delta', 'diamant',
  'dolmen', 'dunes', 'eclipse', 'ecorce', 'ecume', 'elan', 'emeraude', 'enclume',
  'equinoxe', 'erable', 'escale', 'etoile', 'falaise', 'faucon', 'fayard', 'flamme',
  'flocon', 'foret', 'foudre', 'fougere', 'fregate', 'galaxie', 'galet', 'garrigue',
  'gazelle', 'geyser', 'glacier', 'goeland', 'granit', 'gravure', 'griffon', 'halcyon',
  'harmonie', 'harpe', 'helios', 'heron', 'hibou', 'horizon', 'iceberg', 'indigo',
  'iris', 'ivoire', 'jasmin', 'jaspe', 'jonquille', 'kayak', 'lagon', 'lanterne',
  'lavande', 'legende', 'lichen', 'lilas', 'loutre', 'lumiere', 'lynx', 'magma',
  'mangrove', 'marelle', 'maritime', 'melodie', 'menthe', 'mercure', 'meteore', 'mistral',
  'mousson', 'myrtille', 'nacelle', 'nebuleuse', 'neige', 'nimbus', 'noisette', 'nuage',
  'oasis', 'obsidienne', 'ocean', 'olivier', 'ombrelle', 'opale', 'orange', 'orbite',
  'orchidee', 'orion', 'osier', 'oursin', 'palmier', 'panache', 'papillon', 'paradis',
  'pavillon', 'pelican', 'pensee', 'perle', 'phare', 'pivoine', 'plaine', 'planete',
  'plume', 'polaire', 'pommier', 'portique', 'prairie', 'prisme', 'quartz', 'quasar',
  'rafale', 'ravine', 'refuge', 'regatte', 'renard', 'rivage', 'riviere', 'roche',
  'rosace', 'rubis', 'safran', 'saphir', 'savane', 'sequoia', 'sirocco', 'solstice',
  'sommet', 'source', 'stellaire', 'steppe', 'sylphe', 'tempest', 'terrasse', 'tigre',
  'topaze', 'torrent', 'trident', 'tulipe', 'typhon', 'vallee', 'velours', 'verger',
  'vestige', 'vigne', 'violette', 'volcan', 'zephyr', 'zenith',
];

String generateMemorablePassword({
  int words = 4,
  String separator = '-',
  bool capitalize = true,
  bool includeDigit = true,
}) {
  final rng = Random.secure();
  final count = words.clamp(3, 8);
  final chosen = <String>[];
  for (var i = 0; i < count; i++) {
    var w = _kMemorableWords[rng.nextInt(_kMemorableWords.length)];
    if (capitalize && w.isNotEmpty) {
      w = '${w[0].toUpperCase()}${w.substring(1)}';
    }
    chosen.add(w);
  }
  if (includeDigit && chosen.isNotEmpty) {
    final idx = rng.nextInt(chosen.length);
    final digit = rng.nextInt(10);
    chosen[idx] = '${chosen[idx]}$digit';
  }
  return chosen.join(separator);
}

String generatePinCode({int length = 6}) {
  final rng = Random.secure();
  final len = length.clamp(4, 12);
  final buf = StringBuffer();
  for (var i = 0; i < len; i++) {
    buf.write(rng.nextInt(10));
  }
  return buf.toString();
}

/// Builds syntax-highlighted spans: letters in [letterColor], digits in blue, symbols in amber.
List<TextSpan> buildColoredPasswordSpans(
  String password, {
  required Color letterColor,
  double fontSize = 18,
  FontWeight fontWeight = FontWeight.w700,
}) {
  final spans = <TextSpan>[];
  for (var i = 0; i < password.length; i++) {
    final ch = password[i];
    final Color color;
    if (RegExp(r'[0-9]').hasMatch(ch)) {
      color = const Color(0xFF3B82F6);
    } else if (RegExp(r'[a-zA-Z]').hasMatch(ch)) {
      color = letterColor;
    } else {
      color = const Color(0xFFD97706);
    }
    spans.add(
      TextSpan(
        text: ch,
        style: TextStyle(
          color: color,
          fontFamily: 'monospace',
          fontSize: fontSize,
          fontWeight: fontWeight,
        ),
      ),
    );
  }
  return spans;
}
