import 'package:material_ui/material_ui.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/utils/item_search.dart';

/// Offline local brand icon catalog (aligned 1:1 with Desktop `apps/desktop/ui/brands.js`).
/// 100% offline: zero external favicon requests, zero domain leakage.
class BrandEntry {
  final String id;
  final String name;
  final List<String> domains;
  final List<String> keywords;
  final Color? bgColor;
  final Gradient? bgGradient;
  final bool isLightBg;
  final String? svg;
  final String? textMark;
  final Color? textColor;

  const BrandEntry({
    required this.id,
    required this.name,
    required this.domains,
    required this.keywords,
    this.bgColor,
    this.bgGradient,
    this.isLightBg = false,
    this.svg,
    this.textMark,
    this.textColor,
  });
}

const Set<String> kBrandEligibleKinds = {
  'login',
  'password',
  'api_credential',
  'email_account',
  'server',
  'database',
  'software_license',
};

const List<BrandEntry> kBrandCatalog = [
  BrandEntry(
    id: 'microsoft',
    name: 'Microsoft',
    domains: [
      'microsoft.com',
      'live.com',
      'outlook.com',
      'office.com',
      'office365.com',
      'microsoftonline.com',
      'xbox.com',
      'azure.com',
      'bing.com',
      'msn.com',
      'skype.com',
      'onedrive.com',
      'hotmail.com',
    ],
    keywords: ['microsoft', 'outlook', 'office 365', 'azure', 'onedrive', 'xbox'],
    bgColor: Color(0xFFFFFFFF),
    isLightBg: true,
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="5" y="5" width="10" height="10" rx="1" fill="#F25022"/>
      <rect x="17" y="5" width="10" height="10" rx="1" fill="#7FBA00"/>
      <rect x="5" y="17" width="10" height="10" rx="1" fill="#00A4EF"/>
      <rect x="17" y="17" width="10" height="10" rx="1" fill="#FFB900"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'google',
    name: 'Google',
    domains: [
      'google.com',
      'google.fr',
      'gmail.com',
      'googlemail.com',
      'googleusercontent.com',
      'workspace.google.com',
    ],
    keywords: ['google', 'gmail', 'google workspace', 'google cloud'],
    bgColor: Color(0xFFFFFFFF),
    isLightBg: true,
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M26.6 16.3c0-.8-.1-1.6-.2-2.3H16v4.4h6c-.3 1.4-1.1 2.6-2.3 3.4v2.8h3.7c2.2-2 3.2-5 3.2-8.3z" fill="#4285F4"/>
      <path d="M16 27c3 0 5.5-1 7.4-2.7l-3.7-2.8c-1 .7-2.3 1.1-3.7 1.1-2.8 0-5.2-1.9-6.1-4.5H6.1v2.9C8 24.7 11.7 27 16 27z" fill="#34A853"/>
      <path d="M9.9 18.1c-.2-.7-.4-1.4-.4-2.1s.1-1.4.4-2.1V11H6.1C5.4 12.5 5 14.2 5 16s.4 3.5 1.1 5l3.8-2.9z" fill="#FBBC05"/>
      <path d="M16 9.4c1.6 0 3.1.6 4.2 1.6l3.2-3.2C21.5 6 19 5 16 5 11.7 5 8 7.3 6.1 11l3.8 2.9c.9-2.6 3.3-4.5 6.1-4.5z" fill="#EA4335"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'apple',
    name: 'Apple',
    domains: ['apple.com', 'icloud.com', 'appstoreconnect.apple.com', 'developer.apple.com'],
    keywords: ['apple', 'icloud', 'app store'],
    bgColor: Color(0xFF111111),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M20.9 16.7c0-2.6 2.1-3.9 2.2-4-1.2-1.8-3.1-2-3.7-2.1-1.6-.2-3.1.9-3.9.9-.8 0-2-.9-3.3-.9-1.7 0-3.3 1-4.2 2.5-1.8 3.1-.5 7.7 1.3 10.2.8 1.2 1.8 2.6 3.2 2.5 1.3-.1 1.8-.8 3.3-.8s2 .8 3.3.8c1.4 0 2.3-1.2 3.1-2.5 1-1.4 1.4-2.8 1.4-2.9-.1 0-2.7-1-2.7-3.7zM18.4 9c.7-.8 1.2-2 1-3.1-1 .1-2.2.7-2.9 1.5-.6.7-1.2 1.9-1 3 1.1.1 2.2-.5 2.9-1.4z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'instagram',
    name: 'Instagram',
    domains: ['instagram.com'],
    keywords: ['instagram'],
    bgGradient: LinearGradient(
      begin: Alignment.topLeft,
      end: Alignment.bottomRight,
      colors: [Color(0xFFF58529), Color(0xFFDD2A7B), Color(0xFF8134AF), Color(0xFF515BD4)],
      stops: [0.0, 0.52, 0.82, 1.0],
    ),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="6.5" width="19" height="19" rx="5.5" fill="none" stroke="#ffffff" stroke-width="2.3"/>
      <circle cx="16" cy="16" r="4.4" fill="none" stroke="#ffffff" stroke-width="2.3"/>
      <circle cx="21.4" cy="10.6" r="1.3" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'facebook',
    name: 'Facebook',
    domains: ['facebook.com', 'fb.com', 'messenger.com', 'meta.com', 'business.facebook.com'],
    keywords: ['facebook', 'meta', 'messenger'],
    bgColor: Color(0xFF1877F2),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M18 27v-9.6h3.2l.5-3.8H18v-2.4c0-1.1.3-1.8 1.9-1.8H22V6c-.4-.1-1.6-.2-3-.2-3 0-5 1.8-5 5.2v2.6h-3.3v3.8H14V27h4z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'threads',
    name: 'Threads',
    domains: ['threads.net', 'threads.com'],
    keywords: ['threads'],
    bgColor: Color(0xFF101010),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M21.2 14.9c-.1-.1-.2-.1-.3-.2-.2-3.4-2.1-5.4-5.2-5.4-1.9 0-3.5.8-4.4 2.2l1.8 1.2c.7-1 1.6-1.4 2.7-1.4 1.7 0 2.7.9 2.9 2.7-.9-.2-1.8-.3-2.8-.2-2.8.2-4.6 1.8-4.5 4.1.1 2.2 1.8 3.7 4.2 3.6 1.9-.1 3.3-.9 4.1-2.2.5-.8.8-1.8.9-2.9.9.6 1.5 1.5 1.5 2.7 0 2.3-2 4.3-5.8 4.3-4.1 0-6.8-2.6-6.8-6.9s2.8-7 6.9-7c4.3 0 6.8 2.6 7.1 6.7h2.1C25.2 10.6 21.8 7 16.4 7 11 7 7.4 10.6 7.4 16s3.5 9 8.9 9c5.1 0 8-2.9 8-6.4 0-1.8-.9-3.1-3.1-3.7zm-5.4 4.5c-1.2.1-2.2-.5-2.3-1.5-.1-1.1.8-1.9 2.4-2 .7 0 1.4 0 2.1.2-.2 2.1-1 3.2-2.2 3.3z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'x',
    name: 'X',
    domains: ['x.com', 'twitter.com'],
    keywords: ['twitter'],
    bgColor: Color(0xFF0F1419),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M18.1 14.3L25.4 6h-1.8l-6.3 7.2L12.3 6H6.5l7.6 11-7.6 8.8h1.8l6.6-7.6 5.3 7.6h5.8l-7.9-11.5zm-2.4 2.8l-.8-1.1L8.9 7.4h2.7l5 7.2.8 1.1 6.5 9.3h-2.7l-5.5-7.9z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'linkedin',
    name: 'LinkedIn',
    domains: ['linkedin.com'],
    keywords: ['linkedin'],
    bgColor: Color(0xFF0A66C2),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="10" cy="10" r="2.1" fill="#ffffff"/>
      <rect x="8.2" y="13.5" width="3.6" height="10.8" rx="0.6" fill="#ffffff"/>
      <path d="M14.2 13.5h3.4v1.5h.1c.5-.9 1.7-1.8 3.4-1.8 3.6 0 4.3 2.4 4.3 5.4v5.7h-3.6v-5c0-1.2 0-2.7-1.7-2.7s-2 1.3-2 2.6v5.1h-3.6V13.5z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'youtube',
    name: 'YouTube',
    domains: ['youtube.com', 'youtu.be'],
    keywords: ['youtube'],
    bgColor: Color(0xFFFF0000),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M13 11.2v9.6l8.4-4.8-8.4-4.8z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'tiktok',
    name: 'TikTok',
    domains: ['tiktok.com'],
    keywords: ['tiktok'],
    bgColor: Color(0xFF111111),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#25F4EE" transform="translate(-0.7,-0.5)"/>
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#FE2C55" transform="translate(0.7,0.5)"/>
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'cloudflare',
    name: 'Cloudflare',
    domains: ['cloudflare.com', 'dash.cloudflare.com', 'workers.dev'],
    keywords: ['cloudflare'],
    bgColor: Color(0xFFFFFFFF),
    isLightBg: true,
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M22.8 21.5H8.6c-1.8 0-3.1-1.3-3.1-3 0-1.5 1.1-2.8 2.6-3 .2-3 2.7-5.4 5.8-5.4 2.6 0 4.8 1.6 5.6 4 .6-.3 1.3-.5 2-.5 2.4 0 4.3 1.9 4.3 4.3 0 2-1.4 3.6-3 3.6z" fill="#F38020"/>
      <path d="M25.6 17.5c.8.3 1.4 1.1 1.4 2 0 1.1-.9 2-2 2h-3.6l.6-3.8c1.1-.6 2.4-.7 3.6-.2z" fill="#FAAE40"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'ovhcloud',
    name: 'OVHcloud',
    domains: ['ovh.com', 'ovhcloud.com', 'ovh.net'],
    keywords: ['ovh', 'ovhcloud'],
    bgColor: Color(0xFFFFFFFF),
    isLightBg: true,
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M5.2 21.5L10.3 11h4.1L9.3 21.5H5.2z" fill="#000E9C"/>
      <path d="M12.2 21.5L17.3 11h4.1l-3.4 7.1h5.8l-1.7 3.4h-9.9z" fill="#0050D7"/>
      <path d="M21.4 17.4L24.5 11h2.4l-3.1 6.4h-2.4z" fill="#000E9C"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'github',
    name: 'GitHub',
    domains: ['github.com', 'github.io'],
    keywords: ['github'],
    bgColor: Color(0xFF161B22),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path fill-rule="evenodd" clip-rule="evenodd" d="M16 6.2c-5.5 0-10 4.5-10 10 0 4.4 2.9 8.2 6.8 9.5.5.1.7-.2.7-.5v-1.8c-2.8.6-3.4-1.3-3.4-1.3-.5-1.2-1.1-1.5-1.1-1.5-.9-.6.1-.6.1-.6 1 .1 1.5 1 1.5 1 .9 1.5 2.4 1.1 2.9.8.1-.6.3-1.1.6-1.3-2.2-.3-4.6-1.1-4.6-5 0-1.1.4-2 1-2.7-.1-.3-.4-1.3.1-2.7 0 0 .8-.3 2.8 1a9.4 9.4 0 015 0c1.9-1.3 2.8-1 2.8-1 .5 1.4.2 2.4.1 2.7.6.7 1 1.6 1 2.7 0 3.9-2.3 4.7-4.6 5 .4.3.7.9.7 1.9v2.8c0 .3.2.6.7.5 4-1.3 6.8-5.1 6.8-9.5 0-5.5-4.5-10-10-10z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'gitlab',
    name: 'GitLab',
    domains: ['gitlab.com'],
    keywords: ['gitlab'],
    bgColor: Color(0xFF171321),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 25.5l4-12.3h-8l4 12.3z" fill="#E24329"/>
      <path d="M16 25.5l-4-12.3H6.5L16 25.5z" fill="#FC6D26"/>
      <path d="M6.5 13.2L5.3 17c-.1.4 0 .8.4 1.1L16 25.5 6.5 13.2z" fill="#FCA326"/>
      <path d="M6.5 13.2H12L9.6 5.9c-.1-.4-.7-.4-.8 0L6.5 13.2z" fill="#E24329"/>
      <path d="M16 25.5l4-12.3h5.5L16 25.5z" fill="#FC6D26"/>
      <path d="M25.5 13.2l1.2 3.8c.1.4 0 .8-.4 1.1L16 25.5l9.5-12.3z" fill="#FCA326"/>
      <path d="M25.5 13.2H20l2.4-7.3c.1-.4.7-.4.8 0l2.3 7.3z" fill="#E24329"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'stripe',
    name: 'Stripe',
    domains: ['stripe.com'],
    keywords: ['stripe'],
    bgColor: Color(0xFF635BFF),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M14.9 12.6c0-.8.7-1.1 1.8-1.1 1.6 0 3.6.5 5.2 1.4V8.5c-1.7-.7-3.4-1-5.2-1-4.3 0-7.1 2.2-7.1 5.9 0 5.7 7.9 4.8 7.9 7.3 0 .9-.8 1.2-2 1.2-1.7 0-4-.7-5.8-1.7v4.5c2 .9 3.9 1.2 5.8 1.2 4.4 0 7.4-2.2 7.4-5.9 0-6.2-8-5.1-8-7.4z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'paypal',
    name: 'PayPal',
    domains: ['paypal.com', 'paypal.me'],
    keywords: ['paypal'],
    bgColor: Color(0xFF003087),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11.6 24.5l.8-5.1h2.4c4.3 0 7.1-2.1 7.8-6.2.4-2.4-.7-4.5-3.4-5.2-.9-.2-2-.3-3.2-.3H11l-2.6 16.8h3.2z" fill="#ffffff"/>
      <path d="M14.3 25.5l.6-4.1h2c3.5 0 5.8-1.7 6.4-5 .3-1.8-.3-3.3-1.8-4.1-.4 3.7-2.9 5.6-6.9 5.6h-2.1l-1.2 7.6h3z" fill="#009CDE"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'amazon',
    name: 'Amazon',
    domains: ['amazon.com', 'amazon.fr', 'amazon.co.uk', 'amazon.de', 'amazon.es', 'amazon.it', 'aws.amazon.com'],
    keywords: ['amazon', 'aws'],
    bgColor: Color(0xFF232F3E),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M19.8 18.6c-.4-.6-.6-1.1-.6-1.9v-4.2c0-1.8.1-3.4-1.2-4.6-1-1-2.7-1.3-4-1.3-2.5 0-5.1 1-5.6 4-.1.3.2.5.4.6l2.5.3c.2 0 .4-.2.5-.5.2-1 1-1.5 2-1.5.5 0 1.2.2 1.5.7.4.6.3 1.4.3 2v.4c-1.5.2-3.5.3-4.9.9-1.6.7-2.7 2.1-2.7 4.2 0 2.7 1.7 4 3.9 4 1.9 0 2.9-.4 4.3-1.9.5.7.6 1 1.5 1.7.2.1.4.1.6-.1l1.7-1.5c.2-.2.1-.4-.2-.7zm-4.2-2.2c0 1.1 0 2.1-.6 3-.5.8-1.2 1.3-2 1.3-1.1 0-1.7-.8-1.7-2.1 0-2.5 2.2-2.9 4.3-2.9v.7z" fill="#ffffff"/>
      <path d="M7 22.8c4.9 3.6 12.1 3.9 17.5 1.1.4-.2.8.2.4.6-2.8 2.5-6.9 3.7-11 3.7-3.4 0-6.8-1.1-9.4-3.1-.4-.3 0-.8.5-.5l2-1.8z" fill="#FF9900"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'slack',
    name: 'Slack',
    domains: ['slack.com'],
    keywords: ['slack'],
    bgColor: Color(0xFF4A154B),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="7" y="13.2" width="6.5" height="2.7" rx="1.35" fill="#36C5F0"/>
      <circle cx="12.1" cy="10.2" r="1.35" fill="#36C5F0"/>
      <rect x="16.1" y="7" width="2.7" height="6.5" rx="1.35" fill="#2EB67D"/>
      <circle cx="21.8" cy="12.1" r="1.35" fill="#2EB67D"/>
      <rect x="18.5" y="16.1" width="6.5" height="2.7" rx="1.35" fill="#ECB22E"/>
      <circle cx="19.9" cy="21.8" r="1.35" fill="#ECB22E"/>
      <rect x="13.2" y="18.5" width="2.7" height="6.5" rx="1.35" fill="#E01E5A"/>
      <circle cx="10.2" cy="19.9" r="1.35" fill="#E01E5A"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'discord',
    name: 'Discord',
    domains: ['discord.com', 'discordapp.com'],
    keywords: ['discord'],
    bgColor: Color(0xFF5865F2),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M23.1 9.5a16.4 16.4 0 00-4.1-1.3c-.2.3-.4.8-.5 1.1a15.3 15.3 0 00-5 0c-.1-.3-.3-.8-.5-1.1a16.4 16.4 0 00-4.1 1.3C6.3 13.4 5.6 17.2 6 21a16.6 16.6 0 005 2.5c.4-.5.8-1.1 1.1-1.8-.6-.2-1.2-.5-1.7-.8.1-.1.3-.2.4-.3 3.3 1.5 7 1.5 10.3 0 .1.1.3.2.4.3-.6.3-1.1.6-1.7.8.3.7.7 1.3 1.1 1.8a16.6 16.6 0 005-2.5c.5-4.3-.8-8.1-2.8-11.5zM12.7 18.7c-1 0-1.8-.9-1.8-2s.8-2 1.8-2 1.8.9 1.8 2-.8 2-1.8 2zm6.6 0c-1 0-1.8-.9-1.8-2s.8-2 1.8-2 1.8.9 1.8 2-.8 2-1.8 2z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'notion',
    name: 'Notion',
    domains: ['notion.so', 'notion.site'],
    keywords: ['notion'],
    bgColor: Color(0xFFFFFFFF),
    isLightBg: true,
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="6.5" width="19" height="19" rx="3.2" fill="none" stroke="#111111" stroke-width="2.1"/>
      <path d="M12.2 21.5V10.8h2.2l5 7.2v-7.2h2.2v10.7h-2.1l-5.1-7.4v7.4h-2.2z" fill="#111111"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'figma',
    name: 'Figma',
    domains: ['figma.com'],
    keywords: ['figma'],
    bgColor: Color(0xFF1E1E1E),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M13 6.5h3v6.3h-3a3.15 3.15 0 110-6.3z" fill="#F24E1E"/>
      <path d="M16 6.5h3a3.15 3.15 0 110 6.3h-3V6.5z" fill="#FF7262"/>
      <path d="M13 12.8h3v6.3h-3a3.15 3.15 0 110-6.3z" fill="#A259FF"/>
      <circle cx="19.1" cy="16" r="3.15" fill="#1ABCFE"/>
      <path d="M13 19.1h3v3.15a3.15 3.15 0 11-3-3.15z" fill="#0ACF83"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'vercel',
    name: 'Vercel',
    domains: ['vercel.com', 'vercel.app'],
    keywords: ['vercel'],
    bgColor: Color(0xFF000000),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 8l9.5 16h-19L16 8z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'supabase',
    name: 'Supabase',
    domains: ['supabase.com', 'supabase.co'],
    keywords: ['supabase'],
    bgColor: Color(0xFF1C1C1C),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M17.6 25.4c-.5.6-1.5.3-1.5-.5v-7.5h7.6c1.2 0 1.9 1.4 1.1 2.3l-7.2 5.7z" fill="#3ECF8E"/>
      <path d="M14.4 6.6c.5-.6 1.5-.3 1.5.5v7.5H8.3c-1.2 0-1.9-1.4-1.1-2.3l7.2-5.7z" fill="#3ECF8E" opacity="0.72"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'openai',
    name: 'OpenAI',
    domains: ['openai.com', 'chatgpt.com'],
    keywords: ['openai', 'chatgpt'],
    bgColor: Color(0xFF10A37F),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="8.2" fill="none" stroke="#ffffff" stroke-width="2.1"/>
      <polygon points="16,10.5 20.8,13.2 20.8,18.8 16,21.5 11.2,18.8 11.2,13.2" fill="none" stroke="#ffffff" stroke-width="1.8"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'anthropic',
    name: 'Claude',
    domains: ['anthropic.com', 'claude.ai'],
    keywords: ['anthropic', 'claude'],
    bgColor: Color(0xFFD97757),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11.8 23L16 9h2.6l4.2 14h-2.5l-.9-3.2h-4.8L13.7 23h-1.9zm3.5-5.3h3.4L17 12l-1.7 5.7z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'spotify',
    name: 'Spotify',
    domains: ['spotify.com'],
    keywords: ['spotify'],
    bgColor: Color(0xFF1DB954),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M8.8 13.1c4.5-1.3 10.6-1 14.5 1.2" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round"/>
      <path d="M9.8 17.3c3.7-1 8.8-.8 12.1 1" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"/>
      <path d="M10.8 21.2c2.9-.7 7-.6 9.7.8" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'netflix',
    name: 'Netflix',
    domains: ['netflix.com'],
    keywords: ['netflix'],
    bgColor: Color(0xFF141414),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M10.5 25V7h3.2l4.6 11.4V7h3.2v18h-3.2l-4.6-11.5V25h-3.2z" fill="#E50914"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'dropbox',
    name: 'Dropbox',
    domains: ['dropbox.com'],
    keywords: ['dropbox'],
    bgColor: Color(0xFF0061FF),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <polygon points="11.5,8 6,11.6 11.5,15.2 16,11.6" fill="#ffffff"/>
      <polygon points="20.5,8 16,11.6 20.5,15.2 26,11.6" fill="#ffffff"/>
      <polygon points="6,18.8 11.5,22.4 16,18.8 11.5,15.2" fill="#ffffff"/>
      <polygon points="20.5,15.2 16,18.8 20.5,22.4 26,18.8" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'adobe',
    name: 'Adobe',
    domains: ['adobe.com'],
    keywords: ['adobe'],
    bgColor: Color(0xFFFF0000),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <polygon points="8,7 14.5,7 8,25" fill="#ffffff"/>
      <polygon points="24,7 17.5,7 24,25" fill="#ffffff"/>
      <polygon points="16,13.6 19.6,23.5 17,23.5 15.8,20.3 13.4,20.3" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'shopify',
    name: 'Shopify',
    domains: ['shopify.com', 'myshopify.com'],
    keywords: ['shopify'],
    bgColor: Color(0xFF95BF47),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M22.2 10.2h-2.1c-.2-2-1.8-3.4-3.7-3.4s-3.5 1.4-3.7 3.4H10.6l-1.3 14.5h14.2l-1.3-14.5zm-5.8-1.6c1 0 1.8.7 2 1.6h-4c.2-.9 1-1.6 2-1.6z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'proton',
    name: 'Proton',
    domains: ['proton.me', 'protonmail.com', 'protonvpn.com'],
    keywords: ['proton', 'protonmail'],
    bgColor: Color(0xFF6D4AFF),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M8 10.5c0-.9 1-1.5 1.8-1l6.2 4.1 6.2-4.1c.8-.5 1.8.1 1.8 1V22c0 1.1-.9 2-2 2H10c-1.1 0-2-.9-2-2V10.5z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'airbnb',
    name: 'Airbnb',
    domains: ['airbnb.com', 'airbnb.fr'],
    keywords: ['airbnb'],
    bgColor: Color(0xFFFF5A5F),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 7.5c-2.6 0-7.2 9.4-7.2 13 0 2.5 1.8 4 4 4 1.4 0 2.4-.7 3.2-1.7.8 1 1.8 1.7 3.2 1.7 2.2 0 4-1.5 4-4 0-3.6-4.6-13-7.2-13zm0 12.6c-1.3-1.4-2.1-2.8-2.1-3.9 0-1.1.9-2 2.1-2s2.1.9 2.1 2c0 1.1-.8 2.5-2.1 3.9z" fill="none" stroke="#ffffff" stroke-width="2.1" stroke-linejoin="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'booking',
    name: 'Booking.com',
    domains: ['booking.com'],
    keywords: ['booking'],
    bgColor: Color(0xFF003580),
    textMark: 'B.',
    textColor: Color(0xFFFFFFFF),
  ),
  BrandEntry(
    id: 'whatsapp',
    name: 'WhatsApp',
    domains: ['whatsapp.com', 'web.whatsapp.com'],
    keywords: ['whatsapp'],
    bgColor: Color(0xFF25D366),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 7.2c-4.8 0-8.8 3.9-8.8 8.7 0 1.6.4 3.1 1.2 4.5L7.2 25l4.7-1.2c1.3.7 2.7 1.1 4.1 1.1 4.8 0 8.8-3.9 8.8-8.8S20.8 7.2 16 7.2z" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linejoin="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'telegram',
    name: 'Telegram',
    domains: ['telegram.org', 't.me'],
    keywords: ['telegram'],
    bgColor: Color(0xFF26A5E4),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M24.2 8.8L7.6 15.2c-1.1.4-1.1 1.1-.2 1.4l4.2 1.3 9.8-6.2c.5-.3.9-.1.5.2l-7.9 7.1-.3 4.3c.4 0 .6-.2.9-.4l2.1-2 4.4 3.2c.8.4 1.4.2 1.6-.7l2.9-13.6c.3-1.2-.4-1.7-1.4-1z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'reddit',
    name: 'Reddit',
    domains: ['reddit.com'],
    keywords: ['reddit'],
    bgColor: Color(0xFFFF4500),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <ellipse cx="16" cy="18.2" rx="7.6" ry="5.5" fill="#ffffff"/>
      <circle cx="13.2" cy="17.6" r="1.2" fill="#FF4500"/>
      <circle cx="18.8" cy="17.6" r="1.2" fill="#FF4500"/>
      <path d="M13.3 20.6c1.5 1 3.9 1 5.4 0" fill="none" stroke="#FF4500" stroke-width="1.4" stroke-linecap="round"/>
      <path d="M16 12.7l1.3-4.2 3.3.8" fill="none" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="21.4" cy="9.5" r="1.4" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'twitch',
    name: 'Twitch',
    domains: ['twitch.tv'],
    keywords: ['twitch'],
    bgColor: Color(0xFF9146FF),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M9.5 7L7.5 10.6V23h4.5v2.5L14.8 23h3.5l5.7-5.7V7H9.5zm12.5 9.4l-2.6 2.6h-4.5l-2.3 2.2V19H9.8V9.2H22v7.2z" fill="#ffffff"/>
      <rect x="14.2" y="11.6" width="1.8" height="4.4" fill="#ffffff"/>
      <rect x="18.2" y="11.6" width="1.8" height="4.4" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'yahoo',
    name: 'Yahoo',
    domains: ['yahoo.com', 'yahoo.fr'],
    keywords: ['yahoo'],
    bgColor: Color(0xFF6001D2),
    textMark: 'y!',
    textColor: Color(0xFFFFFFFF),
  ),
  BrandEntry(
    id: 'revolut',
    name: 'Revolut',
    domains: ['revolut.com'],
    keywords: ['revolut'],
    bgColor: Color(0xFF191C1F),
    textMark: 'R',
    textColor: Color(0xFFFFFFFF),
  ),
  BrandEntry(
    id: 'qonto',
    name: 'Qonto',
    domains: ['qonto.com'],
    keywords: ['qonto'],
    bgColor: Color(0xFF1D1D1F),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="15.5" r="6.5" fill="none" stroke="#ffffff" stroke-width="2.6"/>
      <path d="M19.5 19l3.5 3.5" stroke="#ffffff" stroke-width="2.6" stroke-linecap="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'wise',
    name: 'Wise',
    domains: ['wise.com', 'transferwise.com'],
    keywords: ['wise', 'transferwise'],
    bgColor: Color(0xFF9FE870),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M12.2 14.5L9 10h14.5l-4.5 13h-3.1l3.3-9.5h-5.8l2 2.9-3.2 2.6h5.5" fill="none" stroke="#163300" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'impots',
    name: 'Impots.gouv.fr',
    domains: ['impots.gouv.fr', 'urssaf.fr', 'ameli.fr', 'service-public.fr', 'franceconnect.gouv.fr', 'inpi.fr'],
    keywords: ['impots', 'urssaf', 'ameli', 'franceconnect', 'service-public'],
    bgColor: Color(0xFF000091),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6" y="9" width="6.7" height="14" rx="1" fill="#0055A4"/>
      <rect x="12.7" y="9" width="6.6" height="14" fill="#ffffff"/>
      <rect x="19.3" y="9" width="6.7" height="14" rx="1" fill="#EF4135"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'docker',
    name: 'Docker',
    domains: ['docker.com', 'hub.docker.com'],
    keywords: ['docker'],
    bgColor: Color(0xFF2496ED),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="9" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="13" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="17" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="13" y="9.5" width="3" height="2.6" fill="#ffffff"/>
      <path d="M7.5 17h15.2c1.2 0 2.3-.5 2.8-1.4.8.5 1.3 1.3 1.2 2.3-.3 3.2-3.4 5.8-8.2 5.8-5.5 0-9.6-2.5-10.7-6.7z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'sentry',
    name: 'Sentry',
    domains: ['sentry.io'],
    keywords: ['sentry'],
    bgColor: Color(0xFF362D59),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 8.5l8.5 14.5h-4.2L16 15.6 11.7 23H7.5L16 8.5z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'resend',
    name: 'Resend',
    domains: ['resend.com'],
    keywords: ['resend'],
    bgColor: Color(0xFF000000),
    textMark: 'R',
    textColor: Color(0xFFFFFFFF),
  ),
  BrandEntry(
    id: 'zoom',
    name: 'Zoom',
    domains: ['zoom.us', 'zoom.com'],
    keywords: ['zoom'],
    bgColor: Color(0xFF2D8CFF),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="11" width="13" height="10" rx="2.6" fill="#ffffff"/>
      <polygon points="20.5,14 25.5,11 25.5,21 20.5,18" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'atlassian',
    name: 'Atlassian',
    domains: ['atlassian.com', 'jira.com', 'trello.com', 'bitbucket.org'],
    keywords: ['atlassian', 'jira', 'trello', 'bitbucket'],
    bgColor: Color(0xFF0052CC),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M12.3 15.6c-.4-.5-1.1-.5-1.4.1L7 23.6c-.3.6.1 1.2.8 1.2h5.9c.4 0 .7-.2.9-.6 1.2-2.5.4-6.2-2.3-8.6z" fill="#2684FF"/>
      <path d="M15.4 7.7c-1.5 2.4-1.6 5.4-.4 8.2l4.1 8.3c.2.4.5.6.9.6h5.3c.6 0 1-.6.8-1.2L17 7.7c-.3-.6-1.2-.6-1.6 0z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'scaleway',
    name: 'Scaleway',
    domains: ['scaleway.com', 'online.net'],
    keywords: ['scaleway'],
    bgColor: Color(0xFF4F0599),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11 11.5h10v3.2h-6.8v2.6H21v3.2H11v-3.2h6.8v-2.6H11v-3.2z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'hetzner',
    name: 'Hetzner',
    domains: ['hetzner.com', 'hetzner.de'],
    keywords: ['hetzner'],
    bgColor: Color(0xFFD50C2D),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M9.5 8.5h3.6v5.8h5.8V8.5h3.6v15h-3.6v-6h-5.8v6H9.5v-15z" fill="#ffffff"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'linear',
    name: 'Linear',
    domains: ['linear.app'],
    keywords: ['linear'],
    bgColor: Color(0xFF5E6AD2),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="8.2" fill="none" stroke="#ffffff" stroke-width="2.1"/>
      <path d="M10.5 18.5l8 3M9.5 15l10 3.8M11 11.5l10 4" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round"/>
    </svg>''',
  ),
  BrandEntry(
    id: 'revenuecat',
    name: 'RevenueCat',
    domains: ['revenuecat.com'],
    keywords: ['revenuecat'],
    bgColor: Color(0xFFF25A5A),
    svg: '''<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="7.5" fill="none" stroke="#ffffff" stroke-width="2.4"/>
      <circle cx="16" cy="16" r="2.6" fill="#ffffff"/>
    </svg>''',
  ),
];

const List<(Color, Color)> _monogramPalettes = [
  (Color(0xFFECE6D8), Color(0xFF5C4B2C)),
  (Color(0xFFE5E2F5), Color(0xFF463B8A)),
  (Color(0xFFDFF0E6), Color(0xFF1F5D3A)),
  (Color(0xFFF4E2D8), Color(0xFF7A3B20)),
  (Color(0xFFDCEAF7), Color(0xFF1D4E89)),
  (Color(0xFFF3DFE8), Color(0xFF7E2B53)),
  (Color(0xFFE3EDE1), Color(0xFF365B32)),
  (Color(0xFFEAE5DF), Color(0xFF4D463F)),
];

int _fnv1aHash(String str) {
  var hash = 2166136261;
  for (var i = 0; i < str.length; i++) {
    hash ^= str.codeUnitAt(i);
    hash = (hash * 16777619) & 0xFFFFFFFF;
  }
  return hash;
}

BrandEntry? detectBrand({required String title, required List<String> urls}) {
  final hosts = <String>[];
  for (final raw in urls) {
    final host = extractHostClean(raw);
    if (host.isNotEmpty) hosts.add(host);
  }

  // 1. Exact or subdomain match on URL host
  for (final host in hosts) {
    for (final brand in kBrandCatalog) {
      if (brand.domains.any((d) => host == d || host.endsWith('.$d'))) {
        return brand;
      }
    }
  }

  // 2. Clear word-boundary match on title
  final titleNorm = normalizeSearchText(title);
  if (titleNorm.isNotEmpty) {
    for (final brand in kBrandCatalog) {
      for (final kw in brand.keywords) {
        final escaped = RegExp.escape(kw);
        final boundary = RegExp('(^|[^a-z0-9])$escaped(\$|[^a-z0-9])');
        if (boundary.hasMatch(titleNorm)) return brand;
      }
      for (final domain in brand.domains) {
        final escaped = RegExp.escape(domain);
        final boundary = RegExp('(^|[^a-z0-9-])$escaped(\$|[^a-z0-9])');
        if (boundary.hasMatch(titleNorm)) return brand;
      }
    }
  }

  return null;
}

String _monogramLetters(String title) {
  final clean = stripUrlPrefix(title.trim());
  final words = clean.split(RegExp(r'[\s._-]+')).where((w) => w.isNotEmpty).toList();
  if (words.length >= 2) {
    return (words[0][0] + words[1][0]).toUpperCase();
  }
  if (clean.length >= 2) {
    return clean[0].toUpperCase() + clean[1].toLowerCase();
  }
  if (clean.length == 1) {
    return clean[0].toUpperCase();
  }
  return 'LV';
}

/// Renders either an offline local SVG brand logo, a colored monogram badge,
/// or the category badge (aligned with Desktop `makeItemIcon`).
class ItemBrandBadge extends StatelessWidget {
  final String kind;
  final String title;
  final List<String> urls;
  final bool showWebsiteIcons;
  final double size;
  final double borderRadius;

  const ItemBrandBadge({
    super.key,
    required this.kind,
    required this.title,
    required this.urls,
    this.showWebsiteIcons = true,
    this.size = 40,
    this.borderRadius = 11,
  });

  @override
  Widget build(BuildContext context) {
    final effectiveKind = kind.isEmpty ? 'login' : kind;
    if (showWebsiteIcons) {
      final brand = detectBrand(title: title, urls: urls);
      if (brand != null && (effectiveKind == 'login' || kBrandEligibleKinds.contains(effectiveKind))) {
        return _buildBrandBox(context, brand);
      }
      if (effectiveKind == 'login') {
        return _buildMonogramBox();
      }
    }
    return _buildCategoryBox(effectiveKind);
  }

  Widget _buildBrandBox(BuildContext context, BrandEntry brand) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: brand.bgGradient == null ? brand.bgColor : null,
        gradient: brand.bgGradient,
        borderRadius: BorderRadius.circular(borderRadius),
        border: brand.isLightBg
            ? Border.all(
                color: isDark ? Colors.white.withValues(alpha: 0.14) : Colors.black.withValues(alpha: 0.08),
              )
            : null,
      ),
      alignment: Alignment.center,
      child: brand.textMark != null
          ? Text(
              brand.textMark!,
              style: TextStyle(
                color: brand.textColor ?? Colors.white,
                fontWeight: FontWeight.w800,
                fontSize: size * 0.44,
                height: 1.0,
              ),
            )
          : SvgPicture.string(
              brand.svg!,
              width: size * 0.78,
              height: size * 0.78,
            ),
    );
  }

  Widget _buildMonogramBox() {
    final seed = urls.isNotEmpty && urls.first.trim().isNotEmpty
        ? urls.first.trim()
        : (title.trim().isNotEmpty ? title.trim() : 'localvault');
    final (bg, fg) = _monogramPalettes[_fnv1aHash(seed.toLowerCase()) % _monogramPalettes.length];
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(borderRadius),
      ),
      alignment: Alignment.center,
      child: Text(
        _monogramLetters(title),
        style: TextStyle(
          color: fg,
          fontWeight: FontWeight.w700,
          fontSize: size * 0.36,
          letterSpacing: -0.2,
          height: 1.0,
        ),
      ),
    );
  }

  Widget _buildCategoryBox(String effectiveKind) {
    final cat = categoryMetaOf(effectiveKind);
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: cat.color.withValues(alpha: 0.14),
        borderRadius: BorderRadius.circular(borderRadius),
      ),
      alignment: Alignment.center,
      child: Icon(cat.icon, color: cat.color, size: size * 0.52),
    );
  }
}
