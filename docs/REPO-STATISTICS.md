# Repository statistics

Who commits and when, in the period you pick. Open the Git area and choose **Statistics**, below **All commits**.

## What it shows

- **Commits per month**: one line per person. A period of up to 31 days goes day by day, and one of up to 93 days goes week by week, from Sunday to Saturday.
- **Contributors**: everyone with commits in the period, with the count and the share.
- **Share of each one**: the same people as a ring.
- **Commits per weekday** and **per hour of the day**.

The eight people with the most commits have a color of their own, and the others are summed up in **Others**. Pointing at a name or a slice makes that person stand out in the lines and in the ring. A person keeps the same color when the period changes.

## Period and branches

The page opens on the last 12 months, the current one included. The list has other periods, and the two date fields take any other one, with both days included. A repository with no commits in the last 12 months opens on its whole history.

**All branches** counts the same commits as **All commits**: local branches, remote branches and tags, each commit once. A branch merged with squash counts twice while it exists: its own commits and the squashed one. **Current branch** counts only what the branch you are on contains.

## Who is who

One person often signs commits in more than one way. Orbit counts signatures as one person when they have:

- the same entry in the repository's `.mailmap`, which git applies;
- the same e-mail, except the ones people share, such as `noreply@…` and `root@localhost`;
- the same full name. "Silva, Ana" is "Ana Silva", and a single word is not enough.

The list shows how many signatures were joined, and pointing at the person shows each one. To join signatures these rules do not catch, add them to `.mailmap`:

```
Ana Silva <ana@company.com> ana-old <ana@old-laptop>
```

## Dates and speed

- Days and hours come from the clock of who wrote the commit (the author date and its time zone), so 10 in the morning is 10 in the morning for everyone.
- Merge commits count like any other. A commit without a valid date is left out.
- The whole history is read once with `git log`, in the background, and again only when a branch moves. Changing the period does not run git.
