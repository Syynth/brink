---
"@brink-lang/web": patch
---

`formatDocument` and `formatDocumentDoc` format the file. They used to sort an `.ink` file's knots and do nothing to a `.brink` file. Sorting is still there as the "Sort knots alphabetically" code action. A `.brink` file is indented by its brackets; one with syntax errors comes back unchanged.
