import { useQuery } from "@tanstack/react-query";
import { Folder } from "lucide-react";
import { baseUrl } from "../../api/client";
import type { NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

/** The whole icon library, once, when something asks for it. */
export function useIconLibrary(wanted: boolean) {
  const q = useQuery({
    queryKey: ["icon-library"],
    queryFn: async () => (await import("./lucide")).icons,
    enabled: wanted,
    staleTime: Infinity,
    gcTime: Infinity,
    structuralSharing: false,
  });
  return q.data;
}

export const imageUrl = (f: NzbFolder) =>
  `${baseUrl()}/api/v1/nzb-library/folders/${f.id}/image?v=${f.image_version}`;

/**
 * An uploaded image, an icon of the library, or the plain folder. An icon a later version of the
 * library dropped, or one still loading, shows as the plain folder.
 */
export function FolderIcon({ folder, size = 18 }: { folder: NzbFolder; size?: number }) {
  const library = useIconLibrary(folder.icon != null);
  if (folder.image_version) {
    return (
      <img className={s.folderImage} src={imageUrl(folder)} alt="" width={size} height={size} />
    );
  }
  const Icon = (folder.icon && library?.[folder.icon as keyof typeof library]) || Folder;
  return <Icon size={size} aria-hidden="true" />;
}
