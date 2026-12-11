// @ts-check

/**
 * Local SVG brand icons for recognized websites and services.
 * 100% offline: zero external favicon requests, zero domain leakage.
 *
 * @typedef {{
 *   id: string,
 *   name: string,
 *   domains: string[],
 *   keywords?: string[],
 *   bg: string,
 *   svg: string,
 * }} BrandEntry
 */

/** @type {BrandEntry[]} */
export const BRAND_CATALOG = [
  {
    id: "microsoft",
    name: "Microsoft",
    domains: [
      "microsoft.com",
      "live.com",
      "outlook.com",
      "office.com",
      "office365.com",
      "microsoftonline.com",
      "xbox.com",
      "azure.com",
      "bing.com",
      "msn.com",
      "skype.com",
      "onedrive.com",
      "hotmail.com",
    ],
    keywords: ["microsoft", "outlook", "office 365", "azure", "onedrive", "xbox"],
    bg: "#ffffff",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="5" y="5" width="10" height="10" rx="1" fill="#F25022"/>
      <rect x="17" y="5" width="10" height="10" rx="1" fill="#7FBA00"/>
      <rect x="5" y="17" width="10" height="10" rx="1" fill="#00A4EF"/>
      <rect x="17" y="17" width="10" height="10" rx="1" fill="#FFB900"/>
    </svg>`,
  },
  {
    id: "google",
    name: "Google",
    domains: ["google.com", "google.fr", "gmail.com", "googlemail.com", "googleusercontent.com", "workspace.google.com"],
    keywords: ["google", "gmail", "google workspace", "google cloud"],
    bg: "#ffffff",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M26.6 16.3c0-.8-.1-1.6-.2-2.3H16v4.4h6c-.3 1.4-1.1 2.6-2.3 3.4v2.8h3.7c2.2-2 3.2-5 3.2-8.3z" fill="#4285F4"/>
      <path d="M16 27c3 0 5.5-1 7.4-2.7l-3.7-2.8c-1 .7-2.3 1.1-3.7 1.1-2.8 0-5.2-1.9-6.1-4.5H6.1v2.9C8 24.7 11.7 27 16 27z" fill="#34A853"/>
      <path d="M9.9 18.1c-.2-.7-.4-1.4-.4-2.1s.1-1.4.4-2.1V11H6.1C5.4 12.5 5 14.2 5 16s.4 3.5 1.1 5l3.8-2.9z" fill="#FBBC05"/>
      <path d="M16 9.4c1.6 0 3.1.6 4.2 1.6l3.2-3.2C21.5 6 19 5 16 5 11.7 5 8 7.3 6.1 11l3.8 2.9c.9-2.6 3.3-4.5 6.1-4.5z" fill="#EA4335"/>
    </svg>`,
  },
  {
    id: "apple",
    name: "Apple",
    domains: ["apple.com", "icloud.com", "appstoreconnect.apple.com", "developer.apple.com"],
    keywords: ["apple", "icloud", "app store"],
    bg: "#111111",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M20.9 16.7c0-2.6 2.1-3.9 2.2-4-1.2-1.8-3.1-2-3.7-2.1-1.6-.2-3.1.9-3.9.9-.8 0-2-.9-3.3-.9-1.7 0-3.3 1-4.2 2.5-1.8 3.1-.5 7.7 1.3 10.2.8 1.2 1.8 2.6 3.2 2.5 1.3-.1 1.8-.8 3.3-.8s2 .8 3.3.8c1.4 0 2.3-1.2 3.1-2.5 1-1.4 1.4-2.8 1.4-2.9-.1 0-2.7-1-2.7-3.7zM18.4 9c.7-.8 1.2-2 1-3.1-1 .1-2.2.7-2.9 1.5-.6.7-1.2 1.9-1 3 1.1.1 2.2-.5 2.9-1.4z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "instagram",
    name: "Instagram",
    domains: ["instagram.com"],
    keywords: ["instagram"],
    bg: "linear-gradient(135deg, #F58529 0%, #DD2A7B 52%, #8134AF 82%, #515BD4 100%)",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="6.5" width="19" height="19" rx="5.5" fill="none" stroke="#ffffff" stroke-width="2.3"/>
      <circle cx="16" cy="16" r="4.4" fill="none" stroke="#ffffff" stroke-width="2.3"/>
      <circle cx="21.4" cy="10.6" r="1.3" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "facebook",
    name: "Facebook",
    domains: ["facebook.com", "fb.com", "messenger.com", "meta.com", "business.facebook.com"],
    keywords: ["facebook", "meta", "messenger"],
    bg: "#1877F2",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M18 27v-9.6h3.2l.5-3.8H18v-2.4c0-1.1.3-1.8 1.9-1.8H22V6c-.4-.1-1.6-.2-3-.2-3 0-5 1.8-5 5.2v2.6h-3.3v3.8H14V27h4z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "threads",
    name: "Threads",
    domains: ["threads.net", "threads.com"],
    keywords: ["threads"],
    bg: "#101010",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M21.2 14.9c-.1-.1-.2-.1-.3-.2-.2-3.4-2.1-5.4-5.2-5.4-1.9 0-3.5.8-4.4 2.2l1.8 1.2c.7-1 1.6-1.4 2.7-1.4 1.7 0 2.7.9 2.9 2.7-.9-.2-1.8-.3-2.8-.2-2.8.2-4.6 1.8-4.5 4.1.1 2.2 1.8 3.7 4.2 3.6 1.9-.1 3.3-.9 4.1-2.2.5-.8.8-1.8.9-2.9.9.6 1.5 1.5 1.5 2.7 0 2.3-2 4.3-5.8 4.3-4.1 0-6.8-2.6-6.8-6.9s2.8-7 6.9-7c4.3 0 6.8 2.6 7.1 6.7h2.1C25.2 10.6 21.8 7 16.4 7 11 7 7.4 10.6 7.4 16s3.5 9 8.9 9c5.1 0 8-2.9 8-6.4 0-1.8-.9-3.1-3.1-3.7zm-5.4 4.5c-1.2.1-2.2-.5-2.3-1.5-.1-1.1.8-1.9 2.4-2 .7 0 1.4 0 2.1.2-.2 2.1-1 3.2-2.2 3.3z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "x",
    name: "X",
    domains: ["x.com", "twitter.com"],
    keywords: ["twitter"],
    bg: "#0F1419",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M18.1 14.3L25.4 6h-1.8l-6.3 7.2L12.3 6H6.5l7.6 11-7.6 8.8h1.8l6.6-7.6 5.3 7.6h5.8l-7.9-11.5zm-2.4 2.8l-.8-1.1L8.9 7.4h2.7l5 7.2.8 1.1 6.5 9.3h-2.7l-5.5-7.9z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "linkedin",
    name: "LinkedIn",
    domains: ["linkedin.com"],
    keywords: ["linkedin"],
    bg: "#0A66C2",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="10" cy="10" r="2.1" fill="#ffffff"/>
      <rect x="8.2" y="13.5" width="3.6" height="10.8" rx="0.6" fill="#ffffff"/>
      <path d="M14.2 13.5h3.4v1.5h.1c.5-.9 1.7-1.8 3.4-1.8 3.6 0 4.3 2.4 4.3 5.4v5.7h-3.6v-5c0-1.2 0-2.7-1.7-2.7s-2 1.3-2 2.6v5.1h-3.6V13.5z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "youtube",
    name: "YouTube",
    domains: ["youtube.com", "youtu.be"],
    keywords: ["youtube"],
    bg: "#FF0000",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M13 11.2v9.6l8.4-4.8-8.4-4.8z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "tiktok",
    name: "TikTok",
    domains: ["tiktok.com"],
    keywords: ["tiktok"],
    bg: "#111111",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#25F4EE" transform="translate(-0.7,-0.5)"/>
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#FE2C55" transform="translate(0.7,0.5)"/>
      <path d="M19.8 7h-2.7v12.1c0 1.4-1.1 2.6-2.6 2.6-1.4 0-2.6-1.1-2.6-2.6 0-1.4 1.1-2.6 2.6-2.6.3 0 .6.1.8.1v-2.8c-.3 0-.6-.1-.8-.1-2.9 0-5.3 2.4-5.3 5.3s2.4 5.3 5.3 5.3 5.3-2.4 5.3-5.3v-6.1c1 .8 2.3 1.3 3.7 1.3v-2.7c-2.1 0-3.7-1.6-3.7-3.6z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "cloudflare",
    name: "Cloudflare",
    domains: ["cloudflare.com", "dash.cloudflare.com"],
    keywords: ["cloudflare"],
    bg: "#ffffff",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M22.8 21.5H8.6c-1.8 0-3.1-1.3-3.1-3 0-1.5 1.1-2.8 2.6-3 .2-3 2.7-5.4 5.8-5.4 2.6 0 4.8 1.6 5.6 4 .6-.3 1.3-.5 2-.5 2.4 0 4.3 1.9 4.3 4.3 0 2-1.4 3.6-3 3.6z" fill="#F38020"/>
      <path d="M25.6 17.5c.8.3 1.4 1.1 1.4 2 0 1.1-.9 2-2 2h-3.6l.6-3.8c1.1-.6 2.4-.7 3.6-.2z" fill="#FAAE40"/>
    </svg>`,
  },
  {
    id: "ovhcloud",
    name: "OVHcloud",
    domains: ["ovh.com", "ovhcloud.com", "ovh.net"],
    keywords: ["ovh", "ovhcloud"],
    bg: "#ffffff",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M5.2 21.5L10.3 11h4.1L9.3 21.5H5.2z" fill="#000E9C"/>
      <path d="M12.2 21.5L17.3 11h4.1l-3.4 7.1h5.8l-1.7 3.4h-9.9z" fill="#0050D7"/>
      <path d="M21.4 17.4L24.5 11h2.4l-3.1 6.4h-2.4z" fill="#000E9C"/>
    </svg>`,
  },
  {
    id: "github",
    name: "GitHub",
    domains: ["github.com"],
    keywords: ["github"],
    bg: "#161B22",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path fill-rule="evenodd" clip-rule="evenodd" d="M16 6.2c-5.5 0-10 4.5-10 10 0 4.4 2.9 8.2 6.8 9.5.5.1.7-.2.7-.5v-1.8c-2.8.6-3.4-1.3-3.4-1.3-.5-1.2-1.1-1.5-1.1-1.5-.9-.6.1-.6.1-.6 1 .1 1.5 1 1.5 1 .9 1.5 2.4 1.1 2.9.8.1-.6.3-1.1.6-1.3-2.2-.3-4.6-1.1-4.6-5 0-1.1.4-2 1-2.7-.1-.3-.4-1.3.1-2.7 0 0 .8-.3 2.8 1a9.4 9.4 0 015 0c1.9-1.3 2.8-1 2.8-1 .5 1.4.2 2.4.1 2.7.6.7 1 1.6 1 2.7 0 3.9-2.3 4.7-4.6 5 .4.3.7.9.7 1.9v2.8c0 .3.2.6.7.5 4-1.3 6.8-5.1 6.8-9.5 0-5.5-4.5-10-10-10z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "gitlab",
    name: "GitLab",
    domains: ["gitlab.com"],
    keywords: ["gitlab"],
    bg: "#171321",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 25.5l4-12.3h-8l4 12.3z" fill="#E24329"/>
      <path d="M16 25.5l-4-12.3H6.5L16 25.5z" fill="#FC6D26"/>
      <path d="M6.5 13.2L5.3 17c-.1.4 0 .8.4 1.1L16 25.5 6.5 13.2z" fill="#FCA326"/>
      <path d="M6.5 13.2H12L9.6 5.9c-.1-.4-.7-.4-.8 0L6.5 13.2z" fill="#E24329"/>
      <path d="M16 25.5l4-12.3h5.5L16 25.5z" fill="#FC6D26"/>
      <path d="M25.5 13.2l1.2 3.8c.1.4 0 .8-.4 1.1L16 25.5l9.5-12.3z" fill="#FCA326"/>
      <path d="M25.5 13.2H20l2.4-7.3c.1-.4.7-.4.8 0l2.3 7.3z" fill="#E24329"/>
    </svg>`,
  },
  {
    id: "stripe",
    name: "Stripe",
    domains: ["stripe.com"],
    keywords: ["stripe"],
    bg: "#635BFF",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M14.9 12.6c0-.8.7-1.1 1.8-1.1 1.6 0 3.6.5 5.2 1.4V8.5c-1.7-.7-3.4-1-5.2-1-4.3 0-7.1 2.2-7.1 5.9 0 5.7 7.9 4.8 7.9 7.3 0 .9-.8 1.2-2 1.2-1.7 0-4-.7-5.8-1.7v4.5c2 .9 3.9 1.2 5.8 1.2 4.4 0 7.4-2.2 7.4-5.9 0-6.2-8-5.1-8-7.4z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "paypal",
    name: "PayPal",
    domains: ["paypal.com", "paypal.me"],
    keywords: ["paypal"],
    bg: "#003087",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11.6 24.5l.8-5.1h2.4c4.3 0 7.1-2.1 7.8-6.2.4-2.4-.7-4.5-3.4-5.2-.9-.2-2-.3-3.2-.3H11l-2.6 16.8h3.2z" fill="#ffffff"/>
      <path d="M14.3 25.5l.6-4.1h2c3.5 0 5.8-1.7 6.4-5 .3-1.8-.3-3.3-1.8-4.1-.4 3.7-2.9 5.6-6.9 5.6h-2.1l-1.2 7.6h3z" fill="#009CDE"/>
    </svg>`,
  },
  {
    id: "amazon",
    name: "Amazon",
    domains: ["amazon.com", "amazon.fr", "amazon.co.uk", "amazon.de", "amazon.es", "amazon.it", "aws.amazon.com"],
    keywords: ["amazon", "aws"],
    bg: "#232F3E",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M19.8 18.6c-.4-.6-.6-1.1-.6-1.9v-4.2c0-1.8.1-3.4-1.2-4.6-1-1-2.7-1.3-4-1.3-2.5 0-5.1 1-5.6 4-.1.3.2.5.4.6l2.5.3c.2 0 .4-.2.5-.5.2-1 1-1.5 2-1.5.5 0 1.2.2 1.5.7.4.6.3 1.4.3 2v.4c-1.5.2-3.5.3-4.9.9-1.6.7-2.7 2.1-2.7 4.2 0 2.7 1.7 4 3.9 4 1.9 0 2.9-.4 4.3-1.9.5.7.6 1 1.5 1.7.2.1.4.1.6-.1l1.7-1.5c.2-.2.1-.4-.2-.7zm-4.2-2.2c0 1.1 0 2.1-.6 3-.5.8-1.2 1.3-2 1.3-1.1 0-1.7-.8-1.7-2.1 0-2.5 2.2-2.9 4.3-2.9v.7z" fill="#ffffff"/>
      <path d="M7 22.8c4.9 3.6 12.1 3.9 17.5 1.1.4-.2.8.2.4.6-2.8 2.5-6.9 3.7-11 3.7-3.4 0-6.8-1.1-9.4-3.1-.4-.3 0-.8.5-.5l2-1.8z" fill="#FF9900"/>
    </svg>`,
  },
  {
    id: "slack",
    name: "Slack",
    domains: ["slack.com"],
    keywords: ["slack"],
    bg: "#4A154B",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="7" y="13.2" width="6.5" height="2.7" rx="1.35" fill="#36C5F0"/>
      <circle cx="12.1" cy="10.2" r="1.35" fill="#36C5F0"/>
      <rect x="16.1" y="7" width="2.7" height="6.5" rx="1.35" fill="#2EB67D"/>
      <circle cx="21.8" cy="12.1" r="1.35" fill="#2EB67D"/>
      <rect x="18.5" y="16.1" width="6.5" height="2.7" rx="1.35" fill="#ECB22E"/>
      <circle cx="19.9" cy="21.8" r="1.35" fill="#ECB22E"/>
      <rect x="13.2" y="18.5" width="2.7" height="6.5" rx="1.35" fill="#E01E5A"/>
      <circle cx="10.2" cy="19.9" r="1.35" fill="#E01E5A"/>
    </svg>`,
  },
  {
    id: "discord",
    name: "Discord",
    domains: ["discord.com", "discordapp.com"],
    keywords: ["discord"],
    bg: "#5865F2",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M23.1 9.5a16.4 16.4 0 00-4.1-1.3c-.2.3-.4.8-.5 1.1a15.3 15.3 0 00-5 0c-.1-.3-.3-.8-.5-1.1a16.4 16.4 0 00-4.1 1.3C6.3 13.4 5.6 17.2 6 21a16.6 16.6 0 005 2.5c.4-.5.8-1.1 1.1-1.8-.6-.2-1.2-.5-1.7-.8.1-.1.3-.2.4-.3 3.3 1.5 7 1.5 10.3 0 .1.1.3.2.4.3-.6.3-1.1.6-1.7.8.3.7.7 1.3 1.1 1.8a16.6 16.6 0 005-2.5c.5-4.3-.8-8.1-2.8-11.5zM12.7 18.7c-1 0-1.8-.9-1.8-2s.8-2 1.8-2 1.8.9 1.8 2-.8 2-1.8 2zm6.6 0c-1 0-1.8-.9-1.8-2s.8-2 1.8-2 1.8.9 1.8 2-.8 2-1.8 2z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "notion",
    name: "Notion",
    domains: ["notion.so"],
    keywords: ["notion"],
    bg: "#ffffff",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="6.5" width="19" height="19" rx="3.2" fill="none" stroke="#111111" stroke-width="2.1"/>
      <path d="M12.2 21.5V10.8h2.2l5 7.2v-7.2h2.2v10.7h-2.1l-5.1-7.4v7.4h-2.2z" fill="#111111"/>
    </svg>`,
  },
  {
    id: "figma",
    name: "Figma",
    domains: ["figma.com"],
    keywords: ["figma"],
    bg: "#1E1E1E",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M13 6.5h3v6.3h-3a3.15 3.15 0 110-6.3z" fill="#F24E1E"/>
      <path d="M16 6.5h3a3.15 3.15 0 110 6.3h-3V6.5z" fill="#FF7262"/>
      <path d="M13 12.8h3v6.3h-3a3.15 3.15 0 110-6.3z" fill="#A259FF"/>
      <circle cx="19.1" cy="16" r="3.15" fill="#1ABCFE"/>
      <path d="M13 19.1h3v3.15a3.15 3.15 0 11-3-3.15z" fill="#0ACF83"/>
    </svg>`,
  },
  {
    id: "vercel",
    name: "Vercel",
    domains: ["vercel.com"],
    keywords: ["vercel"],
    bg: "#000000",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 8l9.5 16h-19L16 8z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "supabase",
    name: "Supabase",
    domains: ["supabase.com"],
    keywords: ["supabase"],
    bg: "#1C1C1C",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M17.6 25.4c-.5.6-1.5.3-1.5-.5v-7.5h7.6c1.2 0 1.9 1.4 1.1 2.3l-7.2 5.7z" fill="#3ECF8E"/>
      <path d="M14.4 6.6c.5-.6 1.5-.3 1.5.5v7.5H8.3c-1.2 0-1.9-1.4-1.1-2.3l7.2-5.7z" fill="#3ECF8E" opacity="0.72"/>
    </svg>`,
  },
  {
    id: "openai",
    name: "OpenAI",
    domains: ["openai.com", "chatgpt.com"],
    keywords: ["openai", "chatgpt"],
    bg: "#10A37F",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="8.2" fill="none" stroke="#ffffff" stroke-width="2.1"/>
      <polygon points="16,10.5 20.8,13.2 20.8,18.8 16,21.5 11.2,18.8 11.2,13.2" fill="none" stroke="#ffffff" stroke-width="1.8"/>
    </svg>`,
  },
  {
    id: "anthropic",
    name: "Claude",
    domains: ["anthropic.com", "claude.ai"],
    keywords: ["anthropic", "claude"],
    bg: "#D97757",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11.8 23L16 9h2.6l4.2 14h-2.5l-.9-3.2h-4.8L13.7 23h-1.9zm3.5-5.3h3.4L17 12l-1.7 5.7z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "spotify",
    name: "Spotify",
    domains: ["spotify.com"],
    keywords: ["spotify"],
    bg: "#1DB954",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M8.8 13.1c4.5-1.3 10.6-1 14.5 1.2" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round"/>
      <path d="M9.8 17.3c3.7-1 8.8-.8 12.1 1" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"/>
      <path d="M10.8 21.2c2.9-.7 7-.6 9.7.8" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>
    </svg>`,
  },
  {
    id: "netflix",
    name: "Netflix",
    domains: ["netflix.com"],
    keywords: ["netflix"],
    bg: "#141414",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M10.5 25V7h3.2l4.6 11.4V7h3.2v18h-3.2l-4.6-11.5V25h-3.2z" fill="#E50914"/>
    </svg>`,
  },
  {
    id: "dropbox",
    name: "Dropbox",
    domains: ["dropbox.com"],
    keywords: ["dropbox"],
    bg: "#0061FF",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <polygon points="11.5,8 6,11.6 11.5,15.2 16,11.6" fill="#ffffff"/>
      <polygon points="20.5,8 16,11.6 20.5,15.2 26,11.6" fill="#ffffff"/>
      <polygon points="6,18.8 11.5,22.4 16,18.8 11.5,15.2" fill="#ffffff"/>
      <polygon points="20.5,15.2 16,18.8 20.5,22.4 26,18.8" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "adobe",
    name: "Adobe",
    domains: ["adobe.com"],
    keywords: ["adobe"],
    bg: "#FF0000",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <polygon points="8,7 14.5,7 8,25" fill="#ffffff"/>
      <polygon points="24,7 17.5,7 24,25" fill="#ffffff"/>
      <polygon points="16,13.6 19.6,23.5 17,23.5 15.8,20.3 13.4,20.3" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "shopify",
    name: "Shopify",
    domains: ["shopify.com"],
    keywords: ["shopify"],
    bg: "#95BF47",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M22.2 10.2h-2.1c-.2-2-1.8-3.4-3.7-3.4s-3.5 1.4-3.7 3.4H10.6l-1.3 14.5h14.2l-1.3-14.5zm-5.8-1.6c1 0 1.8.7 2 1.6h-4c.2-.9 1-1.6 2-1.6z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "proton",
    name: "Proton",
    domains: ["proton.me", "protonmail.com", "protonvpn.com"],
    keywords: ["proton", "protonmail"],
    bg: "#6D4AFF",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M8 10.5c0-.9 1-1.5 1.8-1l6.2 4.1 6.2-4.1c.8-.5 1.8.1 1.8 1V22c0 1.1-.9 2-2 2H10c-1.1 0-2-.9-2-2V10.5z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "airbnb",
    name: "Airbnb",
    domains: ["airbnb.com", "airbnb.fr"],
    keywords: ["airbnb"],
    bg: "#FF5A5F",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 7.5c-2.6 0-7.2 9.4-7.2 13 0 2.5 1.8 4 4 4 1.4 0 2.4-.7 3.2-1.7.8 1 1.8 1.7 3.2 1.7 2.2 0 4-1.5 4-4 0-3.6-4.6-13-7.2-13zm0 12.6c-1.3-1.4-2.1-2.8-2.1-3.9 0-1.1.9-2 2.1-2s2.1.9 2.1 2c0 1.1-.8 2.5-2.1 3.9z" fill="none" stroke="#ffffff" stroke-width="2.1" stroke-linejoin="round"/>
    </svg>`,
  },
  {
    id: "booking",
    name: "Booking.com",
    domains: ["booking.com"],
    keywords: ["booking"],
    bg: "#003580",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <text x="16" y="21.5" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-weight="800" font-size="16" fill="#ffffff">B.</text>
    </svg>`,
  },
  {
    id: "whatsapp",
    name: "WhatsApp",
    domains: ["whatsapp.com", "web.whatsapp.com"],
    keywords: ["whatsapp"],
    bg: "#25D366",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 7.2c-4.8 0-8.8 3.9-8.8 8.7 0 1.6.4 3.1 1.2 4.5L7.2 25l4.7-1.2c1.3.7 2.7 1.1 4.1 1.1 4.8 0 8.8-3.9 8.8-8.8S20.8 7.2 16 7.2z" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linejoin="round"/>
    </svg>`,
  },
  {
    id: "telegram",
    name: "Telegram",
    domains: ["telegram.org", "t.me"],
    keywords: ["telegram"],
    bg: "#26A5E4",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M24.2 8.8L7.6 15.2c-1.1.4-1.1 1.1-.2 1.4l4.2 1.3 9.8-6.2c.5-.3.9-.1.5.2l-7.9 7.1-.3 4.3c.4 0 .6-.2.9-.4l2.1-2 4.4 3.2c.8.4 1.4.2 1.6-.7l2.9-13.6c.3-1.2-.4-1.7-1.4-1z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "reddit",
    name: "Reddit",
    domains: ["reddit.com"],
    keywords: ["reddit"],
    bg: "#FF4500",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <ellipse cx="16" cy="18.2" rx="7.6" ry="5.5" fill="#ffffff"/>
      <circle cx="13.2" cy="17.6" r="1.2" fill="#FF4500"/>
      <circle cx="18.8" cy="17.6" r="1.2" fill="#FF4500"/>
      <path d="M13.3 20.6c1.5 1 3.9 1 5.4 0" fill="none" stroke="#FF4500" stroke-width="1.4" stroke-linecap="round"/>
      <path d="M16 12.7l1.3-4.2 3.3.8" fill="none" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="21.4" cy="9.5" r="1.4" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "twitch",
    name: "Twitch",
    domains: ["twitch.tv"],
    keywords: ["twitch"],
    bg: "#9146FF",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M9.5 7L7.5 10.6V23h4.5v2.5L14.8 23h3.5l5.7-5.7V7H9.5zm12.5 9.4l-2.6 2.6h-4.5l-2.3 2.2V19H9.8V9.2H22v7.2z" fill="#ffffff"/>
      <rect x="14.2" y="11.6" width="1.8" height="4.4" fill="#ffffff"/>
      <rect x="18.2" y="11.6" width="1.8" height="4.4" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "yahoo",
    name: "Yahoo",
    domains: ["yahoo.com", "yahoo.fr"],
    keywords: ["yahoo"],
    bg: "#6001D2",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <text x="16" y="21.5" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-weight="800" font-size="16" fill="#ffffff">y!</text>
    </svg>`,
  },
  {
    id: "revolut",
    name: "Revolut",
    domains: ["revolut.com"],
    keywords: ["revolut"],
    bg: "#191C1F",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <text x="16" y="22" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-weight="800" font-size="17" fill="#ffffff">R</text>
    </svg>`,
  },
  {
    id: "qonto",
    name: "Qonto",
    domains: ["qonto.com"],
    keywords: ["qonto"],
    bg: "#1D1D1F",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="15.5" r="6.5" fill="none" stroke="#ffffff" stroke-width="2.6"/>
      <path d="M19.5 19l3.5 3.5" stroke="#ffffff" stroke-width="2.6" stroke-linecap="round"/>
    </svg>`,
  },
  {
    id: "wise",
    name: "Wise",
    domains: ["wise.com", "transferwise.com"],
    keywords: ["wise", "transferwise"],
    bg: "#9FE870",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M12.2 14.5L9 10h14.5l-4.5 13h-3.1l3.3-9.5h-5.8l2 2.9-3.2 2.6h5.5" fill="none" stroke="#163300" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round"/>
    </svg>`,
  },
  {
    id: "impots",
    name: "Impots.gouv.fr",
    domains: ["impots.gouv.fr", "urssaf.fr", "ameli.fr", "service-public.fr", "franceconnect.gouv.fr", "inpi.fr"],
    keywords: ["impots", "urssaf", "ameli", "franceconnect", "service-public"],
    bg: "#000091",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6" y="9" width="6.7" height="14" rx="1" fill="#0055A4"/>
      <rect x="12.7" y="9" width="6.6" height="14" fill="#ffffff"/>
      <rect x="19.3" y="9" width="6.7" height="14" rx="1" fill="#EF4135"/>
    </svg>`,
  },
  {
    id: "docker",
    name: "Docker",
    domains: ["docker.com", "hub.docker.com"],
    keywords: ["docker"],
    bg: "#2496ED",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="9" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="13" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="17" y="13" width="3" height="2.6" fill="#ffffff"/>
      <rect x="13" y="9.5" width="3" height="2.6" fill="#ffffff"/>
      <path d="M7.5 17h15.2c1.2 0 2.3-.5 2.8-1.4.8.5 1.3 1.3 1.2 2.3-.3 3.2-3.4 5.8-8.2 5.8-5.5 0-9.6-2.5-10.7-6.7z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "sentry",
    name: "Sentry",
    domains: ["sentry.io"],
    keywords: ["sentry"],
    bg: "#362D59",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M16 8.5l8.5 14.5h-4.2L16 15.6 11.7 23H7.5L16 8.5z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "resend",
    name: "Resend",
    domains: ["resend.com"],
    keywords: ["resend"],
    bg: "#000000",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <text x="16" y="21.5" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-weight="800" font-size="16" fill="#ffffff">R</text>
    </svg>`,
  },
  {
    id: "zoom",
    name: "Zoom",
    domains: ["zoom.us", "zoom.com"],
    keywords: ["zoom"],
    bg: "#2D8CFF",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <rect x="6.5" y="11" width="13" height="10" rx="2.6" fill="#ffffff"/>
      <polygon points="20.5,14 25.5,11 25.5,21 20.5,18" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "atlassian",
    name: "Atlassian",
    domains: ["atlassian.com", "jira.com", "trello.com", "bitbucket.org"],
    keywords: ["atlassian", "jira", "trello", "bitbucket"],
    bg: "#0052CC",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M12.3 15.6c-.4-.5-1.1-.5-1.4.1L7 23.6c-.3.6.1 1.2.8 1.2h5.9c.4 0 .7-.2.9-.6 1.2-2.5.4-6.2-2.3-8.6z" fill="#2684FF"/>
      <path d="M15.4 7.7c-1.5 2.4-1.6 5.4-.4 8.2l4.1 8.3c.2.4.5.6.9.6h5.3c.6 0 1-.6.8-1.2L17 7.7c-.3-.6-1.2-.6-1.6 0z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "scaleway",
    name: "Scaleway",
    domains: ["scaleway.com", "online.net"],
    keywords: ["scaleway"],
    bg: "#4F0599",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M11 11.5h10v3.2h-6.8v2.6H21v3.2H11v-3.2h6.8v-2.6H11v-3.2z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "hetzner",
    name: "Hetzner",
    domains: ["hetzner.com", "hetzner.de"],
    keywords: ["hetzner"],
    bg: "#D50C2D",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <path d="M9.5 8.5h3.6v5.8h5.8V8.5h3.6v15h-3.6v-6h-5.8v6H9.5v-15z" fill="#ffffff"/>
    </svg>`,
  },
  {
    id: "linear",
    name: "Linear",
    domains: ["linear.app"],
    keywords: ["linear"],
    bg: "#5E6AD2",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="8.2" fill="none" stroke="#ffffff" stroke-width="2.1"/>
      <path d="M10.5 18.5l8 3M9.5 15l10 3.8M11 11.5l10 4" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round"/>
    </svg>`,
  },
  {
    id: "revenuecat",
    name: "RevenueCat",
    domains: ["revenuecat.com"],
    keywords: ["revenuecat"],
    bg: "#F25A5A",
    svg: `<svg viewBox="0 0 32 32" xmlns="http://www.w3.org/2000/svg">
      <circle cx="16" cy="16" r="7.5" fill="none" stroke="#ffffff" stroke-width="2.4"/>
      <circle cx="16" cy="16" r="2.6" fill="#ffffff"/>
    </svg>`,
  },
];

/** Warm pastel monogram palettes for unrecognized websites (matching 1Password aesthetics) */
const MONOGRAM_PALETTES = [
  { bg: "#ECE6D8", fg: "#5C4B2C" },
  { bg: "#E5E2F5", fg: "#463B8A" },
  { bg: "#DFF0E6", fg: "#1F5D3A" },
  { bg: "#F4E2D8", fg: "#7A3B20" },
  { bg: "#DCEAF7", fg: "#1D4E89" },
  { bg: "#F3DFE8", fg: "#7E2B53" },
  { bg: "#E3EDE1", fg: "#365B32" },
  { bg: "#EAE5DF", fg: "#4D463F" },
];

/** @param {string} str */
function hashString(str) {
  let hash = 2166136261;
  for (let i = 0; i < str.length; i += 1) {
    hash ^= str.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return hash >>> 0;
}

const HOSTING_SUFFIXES = [
  "workers.dev",
  "pages.dev",
  "vercel.app",
  "netlify.app",
  "fly.dev",
  "github.io",
  "gitlab.io",
  "onrender.com",
  "railway.app",
  "herokuapp.com",
  "web.app",
  "firebaseapp.com",
  "azurewebsites.net",
  "appspot.com",
  "cloudfront.net",
  "trycloudflare.com",
  "ngrok-free.app",
  "ngrok.io",
  "replit.app",
  "lovable.app",
  "bolt.host",
  "deno.dev",
  "surge.sh",
  "pythonanywhere.com",
  "myshopify.com",
  "webflow.io",
  "framer.website",
  "notion.site",
  "carrd.co",
  "supabase.co",
];

const MULTI_PART_TLDS = new Set([
  "co.uk",
  "org.uk",
  "ac.uk",
  "gov.uk",
  "com.au",
  "net.au",
  "org.au",
  "co.jp",
  "ne.jp",
  "co.nz",
  "com.br",
  "com.mx",
  "co.za",
  "co.in",
  "com.sg",
  "com.hk",
  "com.tw",
  "com.tr",
  "com.ar",
  "com.co",
  "gouv.fr",
  "asso.fr",
  "com.fr",
  "co.il",
  "co.kr",
  "com.cn",
  "com.es",
  "com.pl",
  "com.ua",
]);

const NOISE_SUBDOMAINS = new Set([
  "www",
  "app",
  "apps",
  "login",
  "signin",
  "auth",
  "oauth",
  "account",
  "accounts",
  "my",
  "portal",
  "dashboard",
  "dash",
  "console",
  "admin",
  "id",
  "sso",
  "mail",
  "m",
  "mobile",
  "secure",
  "web",
  "client",
  "clients",
  "api",
  "staging",
  "stage",
  "dev",
  "beta",
  "preview",
  "prod",
]);

const COMPOUND_WORD_PARTS = new Set([
  "air", "auto", "back", "bank", "base", "bill", "bit", "block", "blue", "book", "bot", "box",
  "brand", "bridge", "build", "card", "cart", "cast", "chat", "check", "clear", "click", "cloud",
  "code", "coin", "compress", "connect", "core", "craft", "credit", "cross", "cyber", "dark",
  "dash", "data", "deep", "dep", "desk", "dev", "doc", "drive", "drop", "easy", "edge", "email",
  "ever", "fast", "file", "fire", "first", "flow", "font", "forge", "form", "frame", "free",
  "front", "full", "gate", "genius", "git", "glint", "good", "green", "grid", "guard", "hash",
  "help", "high", "home", "host", "hotel", "hub", "hyper", "icon", "image", "inbox", "info",
  "insta", "keep", "key", "kiln", "kit", "lab", "labs", "land", "launch", "lead", "lens", "life",
  "light", "line", "link", "list", "live", "load", "lobby", "local", "lock", "log", "logic",
  "mail", "make", "map", "mark", "master", "media", "meet", "memory", "meta", "micro", "mind",
  "mobile", "money", "motion", "name", "net", "next", "node", "note", "nova", "one", "open",
  "pack", "page", "pages", "panel", "pass", "pay", "peak", "photo", "pilot", "pixel", "plan",
  "play", "plus", "pocket", "point", "port", "post", "power", "press", "prime", "print", "pro",
  "proof", "proton", "pulse", "push", "quick", "rail", "rapid", "read", "real", "red", "rocket",
  "safe", "sale", "sales", "scan", "screen", "script", "search", "secure", "seed", "send",
  "sense", "server", "share", "sheet", "shield", "shift", "ship", "shop", "short", "show",
  "side", "sign", "site", "sky", "slack", "slate", "smart", "snap", "social", "soft", "solar",
  "solid", "sonar", "sound", "source", "space", "spark", "speed", "split", "spot", "spring",
  "square", "stack", "stage", "star", "start", "stat", "stock", "store", "story", "stream",
  "studio", "style", "suite", "super", "sure", "swap", "swift", "sync", "table", "tag", "talk",
  "task", "team", "tech", "test", "text", "theme", "think", "time", "tool", "tools", "top",
  "touch", "track", "trade", "tree", "trust", "tube", "turbo", "type", "ultra", "unit", "user",
  "vault", "vector", "video", "view", "voice", "wallet", "watch", "wave", "way", "web", "white",
  "wiki", "wire", "wise", "word", "work", "works", "world", "wright", "write", "zero", "zone",
]);

/** @param {string} rawUrl */
export function extractNormalizedHost(rawUrl) {
  const trimmed = String(rawUrl || "").trim();
  if (!trimmed) return "";
  try {
    const normalized = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
    return new URL(normalized).hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return "";
  }
}

/** @param {string} rawUrl */
function extractHost(rawUrl) {
  return extractNormalizedHost(rawUrl);
}

/** @param {string} word */
function titleCaseToken(word) {
  if (!word) return "";
  if (word.length <= 2 && /^[a-z]+$/.test(word)) {
    return word.toUpperCase();
  }
  return word[0].toUpperCase() + word.slice(1).toLowerCase();
}

/**
 * Format a domain slug into a clean human-readable brand title.
 * Splits known two-word compounds (e.g. `lightframe` -> `LightFrame`, `localvault` -> `LocalVault`).
 * @param {string} slug
 * @returns {string}
 */
function formatBrandSlug(slug) {
  const clean = String(slug || "").trim().toLowerCase();
  if (!clean) return "";
  if (clean.includes("-") || clean.includes("_")) {
    return clean
      .split(/[-_]+/)
      .filter(Boolean)
      .map((part) => titleCaseToken(part))
      .join(" ");
  }
  // Try clean 2-part compound word split when both parts are recognized tech/product words
  if (/^[a-z]{6,24}$/.test(clean) && !COMPOUND_WORD_PARTS.has(clean)) {
    for (let i = 3; i <= clean.length - 3; i += 1) {
      const left = clean.slice(0, i);
      const right = clean.slice(i);
      if (COMPOUND_WORD_PARTS.has(left) && COMPOUND_WORD_PARTS.has(right)) {
        return titleCaseToken(left) + titleCaseToken(right);
      }
    }
  }
  return clean[0].toUpperCase() + clean.slice(1);
}

/**
 * Infer a clean brand title directly from a URL, 100% offline.
 * Handles recognized brands, PaaS hosting suffixes (workers.dev, vercel.app, pages.dev...),
 * multi-part TLDs (co.uk, gouv.fr...), and noise subdomains (www, app, auth, dash...).
 * @param {string} rawUrl
 * @returns {string}
 */
export function inferBrandTitleFromUrl(rawUrl) {
  const host = extractNormalizedHost(rawUrl);
  if (!host) return "";
  if (host === "localhost" || host === "127.0.0.1") return "Localhost";
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host)) return host;

  // 1. Recognized brand catalog match on host
  for (const brand of BRAND_CATALOG) {
    if (brand.domains.some((d) => host === d || host.endsWith(`.${d}`))) {
      return brand.name;
    }
  }

  // 2. Multi-tenant hosting / PaaS platforms (e.g. lightframe.user.workers.dev -> LightFrame)
  for (const suffix of HOSTING_SUFFIXES) {
    if (host.endsWith(`.${suffix}`)) {
      const prefix = host.slice(0, -(suffix.length + 1));
      const labels = prefix.split(".").filter(Boolean);
      const meaningful = labels.filter((l) => !NOISE_SUBDOMAINS.has(l));
      const picked = meaningful[0] || labels[0] || "";
      return formatBrandSlug(picked);
    }
  }

  // 3. Standard domains
  const parts = host.split(".").filter(Boolean);
  if (parts.length < 2) return formatBrandSlug(parts[0] || "");

  const lastTwo = `${parts[parts.length - 2]}.${parts[parts.length - 1]}`;
  const tldLen = parts.length >= 3 && MULTI_PART_TLDS.has(lastTwo) ? 2 : 1;
  const registrableLabel = parts[parts.length - tldLen - 1] || parts[0];
  return formatBrandSlug(registrableLabel);
}

/**
 * Detect a recognized brand for a vault item (from its URLs first, then title).
 * @param {{ title?: string, urls?: string[] }} item
 * @returns {BrandEntry | null}
 */
export function detectBrand(item) {
  if (!item) return null;
  const hosts = [];
  if (Array.isArray(item.urls)) {
    for (const raw of item.urls) {
      const h = extractHost(raw);
      if (h) hosts.push(h);
    }
  }

  // 1. Exact or subdomain match on URL host
  for (const host of hosts) {
    for (const brand of BRAND_CATALOG) {
      if (brand.domains.some((d) => host === d || host.endsWith(`.${d}`))) {
        return brand;
      }
    }
  }

  // 2. Match on title (exact or clear word boundary)
  const titleNorm = String(item.title || "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .trim();

  if (titleNorm) {
    for (const brand of BRAND_CATALOG) {
      const keys = brand.keywords || [brand.id];
      for (const kw of keys) {
        const escaped = kw.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
        const boundary = new RegExp(`(^|[^a-z0-9])${escaped}($|[^a-z0-9])`);
        if (boundary.test(titleNorm)) {
          return brand;
        }
      }
      for (const domain of brand.domains) {
        const escapedDomain = domain.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
        const domainBoundary = new RegExp(`(^|[^a-z0-9-])${escapedDomain}($|[^a-z0-9])`);
        if (domainBoundary.test(titleNorm)) {
          return brand;
        }
      }
    }
  }

  return null;
}

/**
 * Render a custom item logo, local SVG brand logo, locally cached site favicon,
 * or soft colored monogram badge.
 * @param {{ title?: string, urls?: string[] }} item
 * @param {"sm" | "md" | "lg"} [size]
 * @param {{ customIconUrl?: string | null, cachedFaviconUrl?: string | null } | null} [iconOptions]
 * @returns {HTMLElement}
 */
export function makeBrandOrMonogramBadge(item, size = "md", iconOptions = null) {
  const el = document.createElement("span");
  const sizeClass =
    size === "lg"
      ? "brand-badge-lg"
      : size === "sm"
        ? "brand-badge-sm"
        : "brand-badge-md";

  const makeImageBadge = (dataUrl, label) => {
    el.className = `brand-badge brand-badge-light brand-badge-img ${sizeClass}`;
    if (label) el.title = label;
    const img = document.createElement("img");
    img.src = dataUrl;
    img.alt = "";
    img.decoding = "async";
    el.append(img);
    return el;
  };

  // 1. User-selected manual custom icon always takes priority
  if (iconOptions && typeof iconOptions.customIconUrl === "string" && iconOptions.customIconUrl.startsWith("data:image/")) {
    return makeImageBadge(iconOptions.customIconUrl, String(item?.title || ""));
  }

  // 2. Built-in crisp vector SVG brand catalog
  const brand = detectBrand(item);
  if (brand) {
    el.className = `brand-badge ${sizeClass}`;
    el.title = brand.name;
    el.style.background = brand.bg;
    if (brand.bg === "#ffffff") {
      el.classList.add("brand-badge-light");
    }
    el.innerHTML = brand.svg;
    return el;
  }

  // 3. Locally cached site favicon (captured offline from browser cache via extension)
  if (iconOptions && typeof iconOptions.cachedFaviconUrl === "string" && iconOptions.cachedFaviconUrl.startsWith("data:image/")) {
    return makeImageBadge(iconOptions.cachedFaviconUrl, String(item?.title || ""));
  }

  // 4. Smart colored pastel monogram (uses title, or infers brand from URL so it never stays "?")
  const rawTitle = String(item?.title || "").trim();
  const inferred = !rawTitle && Array.isArray(item?.urls) && item.urls[0]
    ? inferBrandTitleFromUrl(item.urls[0])
    : "";
  const label = rawTitle || inferred || "?";
  const clean = label.replace(/^https?:\/\/(www\.)?/i, "");
  const words = clean.split(/[\s._-]+/).filter(Boolean);
  let letters = "LV";
  if (words.length >= 2) {
    letters = (words[0][0] + words[1][0]).toUpperCase();
  } else {
    // CamelCase initials (e.g. LightFrame -> LF, LocalVault -> LV)
    const camelParts = clean.match(/[A-Z][a-z0-9]*/g);
    if (camelParts && camelParts.length >= 2) {
      letters = (camelParts[0][0] + camelParts[1][0]).toUpperCase();
    } else if (clean.length >= 2) {
      letters = clean[0].toUpperCase() + clean[1].toLowerCase();
    } else if (clean.length === 1) {
      letters = clean[0].toUpperCase();
    }
  }

  const seed = (Array.isArray(item?.urls) && item.urls[0]) || label || "localvault";
  const palette = MONOGRAM_PALETTES[hashString(seed.toLowerCase()) % MONOGRAM_PALETTES.length];

  el.className = `brand-badge brand-monogram ${sizeClass}`;
  el.textContent = letters;
  el.style.background = palette.bg;
  el.style.color = palette.fg;
  return el;
}
