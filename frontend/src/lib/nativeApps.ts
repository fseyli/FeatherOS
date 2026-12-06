import type { IconName } from "../components/icons";
import type { Route } from "./router";

export interface NativeApp {
  id: Route;
  name: string;
  icon: IconName;
  tone: string;
  category: "Media" | "System";
  admin?: boolean;
}

export const nativeApps = {
  files: { id: "files", name: "Feather Files", icon: "files", tone: "bg-ink text-white", category: "System" },
  gallery: { id: "gallery", name: "Feather Gallery", icon: "app-gallery", tone: "bg-ink text-white", category: "Media" },
  movies: { id: "movies", name: "Feather Movies", icon: "app-movies", tone: "bg-ink text-white", category: "Media" },
  music: { id: "music", name: "Feather Music", icon: "app-music", tone: "bg-ink text-white", category: "Media" },
  backup: { id: "backup", name: "Feather BackUp", icon: "history", tone: "bg-ink text-white", category: "System", admin: true },
} as const satisfies Record<string, NativeApp>;
