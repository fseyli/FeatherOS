import { useEffect } from "react";
import { avatarUrl, useProfile } from "../store/profile";
import { useAuth } from "../store/auth";
import { initials } from "./desktop/FloatingNav";

/** The signed-in user's picture, or their initials on black. */
export function UserAvatar({ size = 44, className = "" }: { size?: number; className?: string }) {
  const user = useAuth((s) => s.user);
  const { avatarVersion, loadedFor, load } = useProfile();
  useEffect(() => {
    if (user && loadedFor !== user.id) void load(user.id);
  }, [user, loadedFor, load]);
  const style = { width: size, height: size, fontSize: Math.round(size * 0.3) };
  if (user && avatarVersion > 0) {
    return <img src={avatarUrl(user.id, avatarVersion)} alt="" style={style} className={`flex-none rounded-full object-cover ${className}`} />;
  }
  return (
    <span style={style} className={`flex flex-none items-center justify-center rounded-full bg-ink font-semibold text-white ${className}`}>
      {initials(user?.username ?? "?")}
    </span>
  );
}
