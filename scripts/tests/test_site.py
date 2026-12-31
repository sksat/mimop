"""The deployment of the browser client (web/deploy, ci.yml)."""

import base64
import hashlib
import pathlib
import re
import unittest

REPO = pathlib.Path(__file__).resolve().parents[2]


def read(path: str) -> str:
    return (REPO / path).read_text(encoding="utf-8")


class Site(unittest.TestCase):
    def test_policy_allows_the_inline_theme_script(self):
        scripts = re.findall(r"<script>(.*?)</script>", read("web/index.html"), re.S)
        self.assertEqual(len(scripts), 1)
        digest = base64.b64encode(hashlib.sha256(scripts[0].encode()).digest())
        self.assertIn(f"'sha256-{digest.decode()}'", read("web/deploy/_headers"))

    def test_csp_allows_versioned_analytics_script(self):
        # Cloudflare injects beacon.min.js/<version>. A CSP path matches as a
        # prefix only when it ends in a slash.
        self.assertIn(" https://static.cloudflareinsights.com/beacon.min.js/;", read("web/deploy/_headers"))

    def test_only_the_production_environment_deploys_the_public_site(self):
        for path in (REPO / ".github/workflows").glob("*.yml"):
            for job in re.split(r"\n  (?=[a-z][\w-]*:\n)", path.read_text(encoding="utf-8")):
                if "secrets.CLOUDFLARE_API_TOKEN" not in job:
                    continue
                production = "wrangler.production.jsonc" in job
                name = "production" if production else "staging"
                with self.subTest(workflow=path.name):
                    self.assertRegex(job, rf"environment:\n      name: {name}\n")
                    self.assertRegex(job, r"vars\.(SITE|PREVIEW)_DEPLOY_ENABLED == 'true'")

    def test_production_waits_for_every_other_job(self):
        jobs = re.split(r"\n  (?=[a-z][\w-]*:\n)", read(".github/workflows/ci.yml").split("\njobs:")[1])[1:]
        deploy = next(job for job in jobs if job.startswith("deploy:"))
        needs = re.findall(r"^      - ([\w-]+)$", deploy.split("    needs:\n")[1].split("    runs-on:")[0], re.M)
        self.assertCountEqual(needs, {job.split(":")[0] for job in jobs} - {"deploy", "preview"})
        self.assertIn("github.ref == 'refs/heads/main'", deploy)

    def test_deploys_leave_the_domain_to_terraform(self):
        for name in ("production", "staging"):
            self.assertNotRegex(read(f"web/deploy/wrangler.{name}.jsonc"), r'(?m)^\s*"routes?"')


if __name__ == "__main__":
    unittest.main()
