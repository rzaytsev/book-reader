Исправить приоритет правила для файла блокировки npm

In .gitattributes:24, the generic JSON rule overrides the lockfile rule on line 1. Move the package-lock.json rule below the generic JSON rule. Run `git check-attr merge -- package-lock.json example.json`. Expect spruce-lock for package-lock.json and spruce-code for example.json.

A Finding of the review after main of r1#01.

Severity: low
Place: .gitattributes:24

The later *.json rule overrides the earlier package-lock.json rule. git check-attr confirms that package-lock.json selects spruce-code instead of spruce-lock. The repository currently tracks no npm lockfile. Move the specific lockfile rule below the generic JSON rule.