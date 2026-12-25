export const REPOSITORY = 'https://github.com/zirkumflex-group/flexspeak';

export interface Legal {
  name: string;
  street: string;
  town: string;
  country: string;
  email: string;
  /** How many days the web server keeps its log, which has the visitors' IP addresses. */
  logDays: number;
}

/** Whoever runs the site, for the imprint and the privacy page (src/pages/[legal].astro). Both
 * pages, and the links to them, exist only once this is filled in. */
export const LEGAL: Legal | null = null;
