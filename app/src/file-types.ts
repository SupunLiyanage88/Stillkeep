export const categories = ["Images", "Videos", "Audio", "Documents", "Archives", "Other"] as const;
type Category = typeof categories[number];

const images: ReadonlyMap<string, string> = new Map([
  ["avif", "image/avif"], ["bmp", "image/bmp"], ["gif", "image/gif"],
  ["ico", "image/x-icon"], ["jpeg", "image/jpeg"], ["jpg", "image/jpeg"],
  ["png", "image/png"], ["webp", "image/webp"],
]);

const videos: ReadonlyMap<string, string> = new Map([
  ["m4v", "video/mp4"], ["mkv", "video/x-matroska"], ["mov", "video/quicktime"],
  ["mp4", "video/mp4"], ["ogv", "video/ogg"], ["webm", "video/webm"],
]);

const extensions: [Category, ReadonlySet<string>][] = [
  ["Images", new Set(["heic", "heif", "raw", "svg", "tif", "tiff"])],
  ["Videos", new Set(["avi", "flv", "mpeg", "mpg", "wmv"])],
  ["Audio", new Set(["aac", "aiff", "flac", "m4a", "mp3", "ogg", "opus", "wav", "wma"])],
  ["Documents", new Set(["csv", "doc", "docx", "epub", "json", "log", "md", "odf", "odp", "ods", "odt", "pdf", "ppt", "pptx", "rtf", "txt", "xls", "xlsx", "xml", "yaml", "yml"])],
  ["Archives", new Set(["7z", "bz2", "gz", "rar", "tar", "xz", "zip"])],
];

export function fileType(name: string): { category: Category; mime?: string } {
  const dot = name.lastIndexOf(".");
  const extension = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  const image = images.get(extension);
  if (image) return { category: "Images", mime: image };
  const video = videos.get(extension);
  if (video) return { category: "Videos", mime: video };
  const category = extensions.find(([, supported]) => supported.has(extension))?.[0] ?? "Other";
  return { category, mime: undefined };
}
