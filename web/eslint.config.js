import js from '@eslint/js'
import globals from 'globals'
import reactHooks from 'eslint-plugin-react-hooks'
import reactRefresh from 'eslint-plugin-react-refresh'
import tseslint from 'typescript-eslint'
import { defineConfig, globalIgnores } from 'eslint/config'

export default defineConfig([
  globalIgnores(['dist', 'packages/*/dist/**', 'bindings/pkg/**', 'bindings/pkg-node/**', 'bindings/pkg-scenario/**', 'bindings/pkg-scenario-node/**']),
  {
    files: ['**/*.{ts,tsx}'],
    extends: [
      js.configs.recommended,
      tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      reactRefresh.configs.vite,
    ],
    rules: {
      'no-restricted-imports': ['error', {
        patterns: [{
          regex: String.raw`^@sksat/mimop-component-view/(?!data$|component-view\.css(?:\?.*)?$)|(^|/)packages/component-view/src/`,
          message: 'Import the package entry, its data entry or its exported stylesheet.',
        }],
      }],
    },
    languageOptions: {
      ecmaVersion: 2020,
      globals: globals.browser,
    },
  },
])
