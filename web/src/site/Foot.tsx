const REPO = 'https://github.com/Mischa-dev/Dogubako';
export function Foot() {
  return (
    <footer className="ft">
      <p>Dogubako is free and open source under the AGPL-3.0.</p>
      <p>
        <a href="#/about">About</a>
        <a href="#/passport-photo">Passport photos</a>
        <a href={REPO} target="_blank" rel="noopener">GitHub</a>
        <a href="#/docs/self-hosting/overview">Self-hosting</a>
        <a href="#/docs/reference/http-api">API</a>
        <a href="#/docs/project/security">Security</a>
        <a href="#/docs/project/licensing">Licenses</a>
      </p>
    </footer>
  );
}
