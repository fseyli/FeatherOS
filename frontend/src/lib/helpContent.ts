export interface HelpItem {
  label: string;
  desc: string;
}

export interface HelpTopic {
  id: string;
  title: string;
  badge: "Page guide" | "Feature guide";
  summary: string;
  items: HelpItem[];
  whenToUse: string;
  tip?: string;
}

export const PAGE_GUIDE_ORDER = [
  "overview",
  "files",
  "apps",
  "containers",
  "storage",
  "backup",
  "vms",
  "network",
  "monitor",
  "terminal",
  "settings",
  "gallery",
  "music",
  "movies",
] as const;

export const HELP_TOPICS: Record<string, HelpTopic> = {
  /* ---------------- Main Pages ---------------- */
  overview: {
    id: "overview",
    title: "Overview",
    badge: "Page guide",
    summary: "Your home screen. It shows whether the server is healthy and lets you open any app with one click.",
    items: [
      { label: "Health bar", desc: "Four checks: backups, security, ransomware tripwires and alerts. Green means fine. Click one to fix it." },
      { label: "Live numbers", desc: "Processor, memory, storage and network use, updated every few seconds." },
      { label: "Apps", desc: "Every app you installed, plus Gallery, Movies and Music. A green dot means it is running. Click to open it; use ⋯ to start, stop or restart." },
      { label: "Search", desc: "Press Ctrl+K anywhere to jump to a page or an app." },
    ],
    whenToUse: "Open this first to see that everything is green, then launch the app you need.",
  },

  files: {
    id: "files",
    title: "Files",
    badge: "Page guide",
    summary: "Everything stored on your server, in the browser. It works like File Explorer on Windows.",
    items: [
      { label: "Browse and upload", desc: "Open folders, drag files in to upload, and rename, move, copy or zip them." },
      { label: "Preview", desc: "Look at photos, videos, music and text files without downloading them." },
      { label: "Recycle bin", desc: "Deleted files wait here, so you can put them back if you made a mistake." },
      { label: "Share links", desc: "Send someone a download link, with an optional password and expiry date. They don't need an account." },
    ],
    whenToUse: "Any time you want to find, add, tidy or share a file on the server.",
    tip: "The AppData folder holds your apps' settings and data. Don't delete things there unless you are removing the app.",
  },

  apps: {
    id: "apps",
    title: "App Store",
    badge: "Page guide",
    summary: "Find and install apps for your server, such as media servers, ad blockers and photo backup, without any setup files.",
    items: [
      { label: "Install", desc: "Open an app, check the name and port, and press Install. Feather downloads it and starts it for you." },
      { label: "Screenshots and details", desc: "See what an app looks like and what it can access before you install it." },
      { label: "Catalogs", desc: "Apps come from the CasaOS and Runtipi catalogs. Press Sync to fetch the newest list." },
    ],
    whenToUse: "When you want to add new software to your server.",
    tip: "Installed apps appear on Overview. Change their settings later on the Containers page.",
  },

  containers: {
    id: "containers",
    title: "Containers",
    badge: "Page guide",
    summary: "The engine room for your apps. Each app is a stack: one or more containers (small running programs) that work together.",
    items: [
      { label: "Start, stop, restart", desc: "Control each app and see whether it is healthy." },
      { label: "Logs", desc: "Read what an app is printing, which is the first place to look when something breaks." },
      { label: "Edit settings", desc: "Change ports, folders and options. Every change is saved, so you can undo it in one click." },
      { label: "Limits", desc: "Cap how much processor and memory an app may use so it can't slow everything else down." },
    ],
    whenToUse: "When an app misbehaves, needs a setting changed, or needs updating.",
  },

  storage: {
    id: "storage",
    title: "Storage",
    badge: "Page guide",
    summary: "Your drives: how full and healthy they are, and which folders your other computers can open over the home network.",
    items: [
      { label: "Drive health", desc: "Temperature, wear and early-warning signs for every disk." },
      { label: "Pools and snapshots", desc: "Group drives together and take instant restore points you can go back to." },
      { label: "Add a drive", desc: "Set up a new or extra disk, optionally locked with a password." },
      { label: "Shared folders", desc: "Make a folder show up as a network drive on Windows, Mac and phones." },
    ],
    whenToUse: "To check your drives, add a new one, or share a folder with your PC.",
    tip: "Formatting a drive erases everything on it. Double-check the drive name first.",
  },

  backup: {
    id: "backup",
    title: "Backup",
    badge: "Page guide",
    summary: "Automatic, encrypted copies of your important folders, and proof that they can really be restored.",
    items: [
      { label: "Where copies go", desc: "Another folder, a USB drive, or the cloud (S3, Backblaze B2 or SFTP)." },
      { label: "What and when", desc: "Pick folders, how often to back them up, and how many old copies to keep." },
      { label: "Restore test", desc: "Feather unpacks a backup into a test folder to prove it works, not just that it exists." },
      { label: "Recovery file", desc: "One small file with your Feather settings, to rebuild quickly on new hardware." },
    ],
    whenToUse: "Set it up once and it runs by itself. Come back to restore something.",
    tip: "Keep your backup passphrase somewhere other than this server, such as a password manager.",
  },

  vms: {
    id: "vms",
    title: "Virtual machines",
    badge: "Page guide",
    summary: "Run a whole separate computer, such as Windows or Home Assistant OS, inside your server.",
    items: [
      { label: "Create and run", desc: "Give a virtual machine some processor cores, memory and disk space, then start or stop it here." },
      { label: "Graphics cards", desc: "See whether a graphics card can be handed to a virtual machine." },
    ],
    whenToUse: "Only when you need a full operating system. For normal apps, the App Store is lighter and faster.",
  },

  network: {
    id: "network",
    title: "Network",
    badge: "Page guide",
    summary: "How your server connects: its address at home, web addresses for your apps, and reaching it from outside.",
    items: [
      { label: "Address", desc: "See or fix the server's home-network address. A bad change undoes itself, so you can't lock yourself out." },
      { label: "Web addresses", desc: "Give apps a name like photos.example.com with a secure (HTTPS) connection." },
      { label: "Away from home", desc: "Tailscale and WireGuard let you reach the server safely from mobile data or other Wi-Fi." },
    ],
    whenToUse: "To find the server's address or set up access from outside your home.",
  },

  monitor: {
    id: "monitor",
    title: "Monitor",
    badge: "Page guide",
    summary: "Your server's check-up room: live graphs, history, health checks and alerts.",
    items: [
      { label: "Graphs", desc: "Processor, memory, disk and network over minutes, hours or days." },
      { label: "Feather Doctor", desc: "Looks for common problems, such as a full disk or a hot processor, and offers safe fixes." },
      { label: "Alerts", desc: "Important events, with optional messages to your phone (ntfy, Discord, Gotify, Slack)." },
    ],
    whenToUse: "When the server feels slow or warm, or you want a quick health check.",
  },

  terminal: {
    id: "terminal",
    title: "Terminal",
    badge: "Page guide",
    summary: "Type Linux commands on the server straight from your browser. No extra software needed.",
    items: [
      { label: "Admins only", desc: "Only administrators can open it, and every session is recorded in the audit log." },
    ],
    whenToUse: "For advanced fixes when you'd otherwise use SSH.",
    tip: "Commands here run on the real server. Be careful with anything that deletes or formats.",
  },

  settings: {
    id: "settings",
    title: "Settings",
    badge: "Page guide",
    summary: "Updates, accounts and security, power, and optional extras, all in one place.",
    items: [
      { label: "General", desc: "Update Feather, keep the system patched, power and wake settings, and rescue tools." },
      { label: "Account", desc: "Your name, profile picture, password, two-step sign-in and paired phones and PCs." },
      { label: "Security", desc: "Users, firewall, ransomware tripwires and the audit log." },
      { label: "Platform", desc: "Optional power-user tools: automations, multiple servers, templates and imports." },
    ],
    whenToUse: "Each card has its own ! button that explains just that feature.",
  },

  gallery: {
    id: "gallery",
    title: "Gallery",
    badge: "Page guide",
    summary: "All your photos and videos in one timeline, from your server folders and your phone's camera backup.",
    items: [
      { label: "Timeline", desc: "Everything by date. Scroll or use the date bar to jump to a month." },
      { label: "Albums and sharing", desc: "Make albums (or smart albums that fill themselves), share them with family, or send a link." },
      { label: "Explore and map", desc: "Browse by place, camera, type, or see photos on a map." },
      { label: "Edit", desc: "Crop, rotate and adjust light and colour. The original is always kept." },
    ],
    whenToUse: "To look back at photos, organise them, or share them.",
  },

  music: {
    id: "music",
    title: "Music",
    badge: "Page guide",
    summary: "Your own music collection, playing anywhere in Feather and on your phone.",
    items: [
      { label: "Library", desc: "Artists, albums, songs and genres, read from your music files' tags." },
      { label: "Playlists", desc: "Make playlists, or smart playlists that update themselves." },
      { label: "Other apps", desc: "Music apps that speak Subsonic can play your library with a Music app password." },
    ],
    whenToUse: "To listen to your music at home or away.",
  },

  movies: {
    id: "movies",
    title: "Movies",
    badge: "Page guide",
    summary: "Your movies and TV shows, with posters, and you can carry on watching on any device.",
    items: [
      { label: "Continue watching", desc: "Picks up where you stopped, on the web, PC or phone." },
      { label: "Shows", desc: "Seasons and episodes in order, with Next up and Skip intro." },
      { label: "Any file", desc: "If a device can't play a file, the server converts it while you watch." },
      { label: "Age limits", desc: "Admins can set what each account is allowed to watch." },
    ],
    whenToUse: "For movie night, or to download a video to your phone for a trip.",
  },

  /* ---------------- Feature & Settings Card Guides ---------------- */
  trustPanel: {
    id: "trustPanel",
    title: "Server Trust & Posture",
    badge: "Feature guide",
    summary:
      "A 4-pillar safety scorecard showing if your server is fully protected. Click any of the 4 cards to jump straight to the page that fixes it.",
    items: [
      { label: "Backups", desc: "Turns green when you have a recent backup (within 7 days) AND a passed restore drill (within 35 days)." },
      { label: "Security", desc: "Turns green when both the Default-Deny Firewall AND Two-Step Sign-In (2FA) are turned on." },
      { label: "Tripwires", desc: "Turns green when at least one invisible ransomware canary decoy file is armed in /DATA." },
      { label: "Health & Alerts", desc: "Stays green as long as there are no unacknowledged critical server alerts." },
    ],
    whenToUse: "Check this bar whenever you sign in—when all 4 dots are green, the badge switches to Protected.",
  },

  cloudUpdate: {
    id: "cloudUpdate",
    title: "Feather OS Cloud Update",
    badge: "Feature guide",
    summary:
      "Updates the Feather OS Web UI and server engine in-place with one click—no reinstallation, no SSH, and your Docker apps and files stay untouched.",
    items: [
      { label: "GitHub Releases or Custom URL", desc: "Point Feather OS at a GitHub repository (owner/repo) or any HTTPS manifest.json URL to check for new versions automatically." },
      { label: "Manual Package Install", desc: "Paste a direct .tar.gz release URL or upload a .tar.gz update file straight from your computer." },
      { label: "SHA-256 & Automatic Rollback", desc: "Every download is checksum-verified and pre-tested before installing. If the new version fails its health check after restarting, Feather automatically switches back to the previous working version." },
    ],
    whenToUse: "Use this whenever a new Feather OS release is available to get the newest UI and backend improvements safely.",
  },

  abUpdates: {
    id: "abUpdates",
    title: "Transactional A/B OS Updates (RAUC)",
    badge: "Feature guide",
    summary:
      "Full operating-system image updates that write the entire Linux OS onto a spare A/B disk partition so a failed reboot automatically falls back to the previous slot.",
    items: [
      { label: "A/B Slots", desc: "Used on appliance/ISO image installs of Feather OS with dual root partitions." },
      { label: "Standard Debian Installs", desc: "If you installed Feather OS on top of Debian 13, use Feather OS Cloud Update (above) and System Updates (below) instead—you don’t need RAUC bundles." },
    ],
    whenToUse: "Only needed on dedicated dual-slot RAUC disk image installations.",
  },

  aptUpdates: {
    id: "aptUpdates",
    title: "System Updates (Linux Packages)",
    badge: "Feature guide",
    summary:
      "Checks and installs official Debian Linux security patches and system package updates (Docker, Samba, kernel, OpenSSH, etc.) via apt.",
    items: [
      { label: "Refresh", desc: "Checks Debian’s servers for newly released security and software updates." },
      { label: "Install updates", desc: "Applies pending Linux updates cleanly while streaming live progress." },
    ],
    whenToUse: "Run this every few weeks to keep the underlying Linux OS patched and secure.",
  },

  power: {
    id: "power",
    title: "Power & Hardware Profile",
    badge: "Feature guide",
    summary:
      "Controls how your server behaves with sleep, power loss, Wake-on-LAN, and crash recovery—tuned for always-on home servers.",
    items: [
      { label: "Never sleep / prevent suspend", desc: "Stops Linux from putting your server to sleep when idle so your apps and shares stay reachable 24/7." },
      { label: "Wake-on-LAN (WoL)", desc: "Lets you turn your server back on remotely over your network if it’s ever powered off." },
      { label: "Hardware Watchdog", desc: "Automatically reboots the machine if the Linux kernel ever freezes completely." },
      { label: "Lid-closed & Battery UPS", desc: "For laptops repurposed as servers—keeps them running with the lid closed and caps battery charge at 80% to protect battery health." },
    ],
    whenToUse: "Review once during initial setup so your server stays awake 24/7.",
  },

  energy: {
    id: "energy",
    title: "Energy & Maintenance Windows",
    badge: "Feature guide",
    summary:
      "Pick a quiet overnight time window (like 2 AM–5 AM) for heavy background work such as backups, disk scrubs, and updates so your server stays fast and quiet during the day.",
    items: [
      { label: "Maintenance window", desc: "Defines the preferred hours for scheduled background maintenance." },
      { label: "Energy mode & RTC wake", desc: "Optionally put the server on a quiet profile or schedule automatic night shutdown / morning wake-up." },
    ],
    whenToUse: "Use this if your server sits in a bedroom/office or you want heavy jobs to run only at night.",
  },

  recovery: {
    id: "recovery",
    title: "Recovery & Rescue",
    badge: "Feature guide",
    summary:
      "Emergency self-check and repair tools to get your server healthy again if a network setting or boot goes sideways.",
    items: [
      { label: "Rescue Health Check", desc: "Verifies core Feather services, agent socket, and networking are all running properly." },
      { label: "Reset Network to DHCP", desc: "Removes custom static IP configs and returns Ethernet to automatic DHCP without touching your files or apps." },
      { label: "Support Bundle", desc: "Downloads a diagnostic text report with passwords, tokens, and private keys automatically stripped out." },
    ],
    whenToUse: "Use this when troubleshooting a problem or exporting safe diagnostics.",
  },

  users: {
    id: "users",
    title: "Users & Access",
    badge: "Feature guide",
    summary:
      "Create separate Feather OS logins for family members or teammates with the right permission level.",
    items: [
      { label: "Administrator", desc: "Full control over apps, storage, firewall, terminal, and server settings." },
      { label: "Viewer / Standard user", desc: "Can view the dashboard and allowed apps without risking accidental system changes." },
    ],
    whenToUse: "Use this if someone else in your household needs access to the dashboard.",
  },

  security: {
    id: "security",
    title: "Security, 2FA, Sessions & Companion Devices",
    badge: "Feature guide",
    summary:
      "Everything that protects who can sign in to your server and which phones or PCs are paired with it.",
    items: [
      { label: "Two-Step Sign In (TOTP 2FA)", desc: "Adds a 6-digit code from an authenticator app (Google Authenticator, Authy, 1Password, Bitwarden) when logging in—strongly recommended." },
      { label: "Passkeys (WebAuthn)", desc: "Sign in with Windows Hello, Face ID, Touch ID, or a hardware security key instead of typing a password." },
      { label: "Active Sessions & API Tokens", desc: "See every browser currently logged in (and sign out any device remotely) or create scoped tokens for scripts." },
      { label: "Paired Companion Devices", desc: "Pair the Feather Windows tray client and Feather Android app for live stats, one-click SMB mount, and automatic photo/folder backup." },
    ],
    whenToUse: "Turn on 2FA here first, and return here whenever pairing a new phone/PC or revoking an old device.",
  },

  firewall: {
    id: "firewall",
    title: "Firewall & Service Exposure",
    badge: "Feature guide",
    summary:
      "Controls which network ports can reach your server. With Default-Deny on, unexpected connections are automatically blocked while your allowed apps keep working.",
    items: [
      { label: "Default-Deny Protection", desc: "Blocks all unsolicited inbound traffic by default while always protecting Feather OS ports 8080/8443 so you can never lock yourself out." },
      { label: "Allow Port (Custom Rules)", desc: "Open a specific port for LAN or any source—for example, TCP 47831 and UDP 47822 on LAN for Operon Bridge." },
      { label: "Service Exposure Monitor", desc: "Shows every live listening port on your server in real time and marks whether it is local-only, LAN-allowed, protected, or exposed." },
    ],
    whenToUse: "Visit here whenever a host-networked app needs a LAN port opened, or to audit what ports are open on your server.",
    tip: "Docker bridge-mode containers route through Docker NAT automatically; only host-networked apps (like Operon Bridge) need an explicit Allow Port rule here.",
  },

  tripwires: {
    id: "tripwires",
    title: "Ransomware Tripwires & Storage Tiering",
    badge: "Feature guide",
    summary:
      "Two smart storage tools: invisible decoy files that catch ransomware immediately, and automated hot-to-cold file movement.",
    items: [
      { label: "Ransomware Tripwire Canaries", desc: "Plants hidden decoy text files inside your /DATA folders. Feather checks their hashes every minute—if malware ever encrypts or deletes one, Feather fires an instant critical alert." },
      { label: "Storage Tiering (Hot → Cold)", desc: "Optional rule to automatically move older untouched files from a fast SSD folder (hot) to a larger archival drive (cold) after X days." },
    ],
    whenToUse: "Plant 1–2 tripwire canaries (like / and /Media) for free ransomware early-warning. Only set up Storage Tiering if you have multiple drives (fast SSD + big HDD).",
  },

  audit: {
    id: "audit",
    title: "Security Audit Log",
    badge: "Feature guide",
    summary:
      "A chronological history of important actions taken on your server—logins, password changes, firewall edits, backups, updates, and app installs.",
    items: [
      { label: "Who, What, When & IP", desc: "Every entry records the username, action, timestamp, and IP address so you can verify everything that happened on your box." },
    ],
    whenToUse: "Check here if you ever want to review recent admin activity or confirm when an automated job ran.",
  },

  flow: {
    id: "flow",
    title: "Automation (Feather Flow)",
    badge: "Feature guide",
    summary:
      "Simple if-this-then-that automations for your server—automatically react to triggers without writing cron jobs or bash scripts.",
    items: [
      { label: "Triggers & Actions", desc: "Combine conditions (like high CPU temp, low disk space, or a schedule) with automatic actions (like sending an alert or running a backup/maintenance task)." },
    ],
    whenToUse: "Optional—use this when you want your server to take automatic actions on its own.",
  },

  mesh: {
    id: "mesh",
    title: "Feather Mesh",
    badge: "Feature guide",
    summary:
      "Connects multiple Feather OS servers together (for example, a home server and a second off-site server at a family member’s house) so you can monitor and pair them securely.",
    items: [
      { label: "Pairing Tokens & Peers", desc: "Exchange a short-lived pairing token between two Feather OS servers to monitor peer health and ping latency." },
    ],
    whenToUse: "Only needed if you run more than one Feather OS server.",
  },

  blueprints: {
    id: "blueprints",
    title: "Feather Blueprints",
    badge: "Feature guide",
    summary:
      "Captures a snapshot of your server’s configuration (installed stacks, shares, settings) as a reusable template and lets you see what changed over time (diff).",
    items: [
      { label: "Snapshot & Diff", desc: "Save your current known-good setup as a Blueprint, and later compare your live server against it to spot configuration drift." },
    ],
    whenToUse: "Great if you want to document your server setup or replicate the same apps on another machine.",
  },

  migration: {
    id: "migration",
    title: "Migration Center",
    badge: "Feature guide",
    summary:
      "Scans existing CasaOS or ZimaOS app folders, previews any port conflicts safely (dry run), and imports those Docker stacks cleanly into Feather OS.",
    items: [
      { label: "Dry-Run Scan", desc: "Inspects an existing app directory first without changing anything, flagging port conflicts (like port 8080) ahead of time." },
      { label: "Safe Import", desc: "Copies compose definitions into Feather OS’s stack manager while leaving your original source data intact." },
    ],
    whenToUse: "Use this when moving apps over from CasaOS or ZimaOS.",
  },

  halab: {
    id: "halab",
    title: "HA, Feather Lab & Local AI",
    badge: "Feature guide",
    summary:
      "Three optional advanced capabilities: safe test sandboxes for apps, multi-node failover sync, and local AI runtime monitoring.",
    items: [
      { label: "Feather Lab (App Sandboxes)", desc: "Clones an existing Docker app onto a separate test port so you can try out updates or config edits safely, then Promote or Delete it." },
      { label: "HA & Multi-Node Replication", desc: "Keeps a secondary standby Feather OS server synced if you run a two-server high-availability setup." },
      { label: "Local AI Runtime", desc: "Detects local AI engines (like Ollama) and GPU acceleration running on your server." },
    ],
    whenToUse: "Use Feather Lab whenever you want to test a risky app upgrade safely before touching your live app.",
  },
};
