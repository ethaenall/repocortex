declare function ky(url: string, options: {
  fetch: () => Promise<Response>;
  onDownloadProgress: (p: {percent:number; transferredBytes:number; totalBytes:number}) => void;
}): { text: () => Promise<string> };
export default ky;
