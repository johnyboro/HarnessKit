export type Mode = "untracked" | "subscribe" | "manual" | "automatic";
export const MODES: Mode[] = ["untracked", "subscribe", "manual", "automatic"];

export type Profile = {
  name: string;
  harness: string;
  policy?: string;
  assets?: string[];
  documents?: Record<string, string | null>;
};

export type LibrarySnapshot = {
  revision: string;
  manifest: {
    profiles: Record<string, Profile>;
    environments: Record<
      string,
      { name: string; profiles: string[]; skills?: { groups?: string[] } }
    >;
    default_policy?: string;
  };
};

export type LocalRoot = {
  selector: { harness: string; root: string; native_profile: string | null };
  path: string;
  assets: {
    kind: string;
    relative_path: string;
    trackable_document?: boolean;
  }[];
};

export type LocalBinding = {
  profile: string;
  selector: LocalRoot["selector"];
  modes?: Record<string, Mode>;
  trusted_documents?: string[];
  publish_documents?: string[];
  trusted_skills?: { repository: string; path: string }[];
};
