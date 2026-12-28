//! One list out of several servers' lists, page by page. Each server's own order is kept: the
//! next row is always the best of the rows each server would give next. Where every server
//! stood at the end of a page is remembered, so an app that pages through a whole library does
//! not have it read from the start each time.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use futures::future::join_all;
use parking_lot::Mutex;
use serde_json::{Map, Value};

use crate::cluster::{Answer, Ask, Cluster, Pairs};
use crate::ids;
use crate::index::is_outside;

const KEEP: Duration = Duration::from_secs(10 * 60);
const LISTS_MAX: usize = 1000;
const PLACES_MAX: usize = 2000;
const ROUNDS_MAX: usize = 5000;

type Places = BTreeMap<usize, Vec<usize>>;

#[derive(Default)]
pub struct Cursors(Mutex<HashMap<String, (Instant, Places)>>);

impl Cursors {
    /// The last remembered page end at or before `offset`.
    fn before(&self, list: &str, offset: usize) -> Option<(usize, Vec<usize>)> {
        let lists = self.0.lock();
        let (at, places) = lists.get(list)?;
        if at.elapsed() > KEEP {
            return None;
        }
        places.range(..=offset).next_back().map(|(o, p)| (*o, p.clone()))
    }

    fn keep(&self, list: &str, offset: usize, place: Vec<usize>) {
        let mut lists = self.0.lock();
        if lists.len() >= LISTS_MAX {
            lists.retain(|_, (at, _)| at.elapsed() < KEEP);
            if lists.len() >= LISTS_MAX {
                lists.clear();
            }
        }
        let entry = lists
            .entry(list.to_string())
            .or_insert_with(|| (Instant::now(), Places::new()));
        if entry.0.elapsed() > KEEP || entry.1.len() >= PLACES_MAX {
            entry.1.clear();
        }
        entry.0 = Instant::now();
        entry.1.insert(offset, place);
    }
}

#[derive(Clone, Copy)]
pub enum Order {
    /// Every server's first row, then every server's second: a search, ranked by each server.
    Turns,
    /// The whole list of the first server, then the next one's.
    InTurn,
    Up(fn(&Value) -> String),
    Down(fn(&Value) -> String),
}

pub struct List<'a> {
    pub endpoint: &'a str,
    /// The parameters that do not change from page to page.
    pub params: Pairs,
    pub count: &'a str,
    pub offset: &'a str,
    /// Where the rows are: `albumList2`, then `album`.
    pub outer: &'a str,
    pub inner: &'a str,
    pub order: Order,
    /// A page with fewer rows than asked for is the last. Otherwise only an empty one is.
    pub short_is_last: bool,
}

struct Source {
    server: usize,
    /// Rows not used yet, with their place in the server's own list.
    rows: VecDeque<(usize, Value)>,
    next: usize,
    done: bool,
}

impl Source {
    fn place(&self) -> usize {
        self.rows.front().map_or(self.next, |(at, _)| *at)
    }

    fn take(&mut self, rows: Vec<Value>, asked: usize, short_is_last: bool) {
        self.done = rows.is_empty() || (short_is_last && rows.len() < asked);
        let start = self.next;
        self.rows
            .extend(rows.into_iter().enumerate().map(|(i, row)| (start + i, row)));
        self.next = start + asked;
    }
}

pub fn rows_of(reply: &mut Map<String, Value>, outer: &str, inner: &str) -> Vec<Value> {
    match reply.get_mut(outer).map(|o| o[inner].take()) {
        Some(Value::Array(rows)) => rows,
        // Some servers write a list of one as the row itself.
        Some(row @ Value::Object(_)) => vec![row],
        _ => Vec::new(),
    }
}

impl Cluster {
    /// Whether `row` of `server` stays out of a joined list: another server shows it already.
    pub fn left_out(&self, members: &[usize], server: usize, row: &Value) -> bool {
        let index = self.index();
        if is_outside(row) {
            return self.finder(members) != Some(server) || index.owned(members, row);
        }
        row["id"]
            .as_str()
            .is_some_and(|id| index.shown_earlier(members, server, id))
    }

    /// `size` rows of the joined list from `offset` on, their ids marked. `first` holds each
    /// member's first page when it was read already, of `size` rows. When no server gave any of it,
    /// this is the refusal: an empty list would make an app forget its library.
    pub async fn page(
        &self,
        ask: &Ask,
        members: &[usize],
        list: &List<'_>,
        offset: usize,
        size: usize,
        first: Option<Vec<Vec<Value>>>,
    ) -> Result<Vec<Value>, Option<Map<String, Value>>> {
        if size == 0 {
            return Ok(Vec::new());
        }
        let name = {
            // The sign-in's salt changes with each request, and is no part of the list.
            let params: Vec<_> = list
                .params
                .iter()
                .filter(|(n, _)| {
                    !matches!(
                        n.as_str(),
                        "u" | "p" | "t" | "s" | "f" | "callback" | "apiKey" | "jwt"
                    )
                })
                .collect();
            format!(
                "{}\n{}\n{members:?}\n{}\n{params:?}",
                ask.who(),
                list.endpoint,
                list.inner
            )
        };
        let first_given = first.is_some();
        let (mut at, places) = match (&first, self.cursors.before(&name, offset)) {
            (None, Some(found)) => found,
            _ => (0, vec![0; members.len()]),
        };
        let mut sources: Vec<Source> = members
            .iter()
            .zip(places)
            .map(|(server, next)| Source {
                server: *server,
                rows: VecDeque::new(),
                next,
                done: false,
            })
            .collect();
        for (source, rows) in sources.iter_mut().zip(first.into_iter().flatten()) {
            source.take(rows, size, list.short_is_last);
        }
        let page = size.clamp(50, 500);
        let mut out = Vec::new();
        let mut rounds = 0;
        let mut failed = false;
        let mut answered = first_given;
        let mut said_no = None;
        while out.len() < size && rounds < ROUNDS_MAX {
            let empty: Vec<usize> = (0..sources.len())
                .filter(|i| sources[*i].rows.is_empty() && !sources[*i].done)
                .collect();
            let wanted: &[usize] = match list.order {
                // Only the server whose turn it is has to be asked.
                Order::InTurn => match sources.iter().position(|s| !s.rows.is_empty() || !s.done) {
                    Some(turn) if empty.first() == Some(&turn) => &empty[..1],
                    _ => &[],
                },
                _ => &empty,
            };
            if !wanted.is_empty() {
                rounds += 1;
                let pages = join_all(wanted.iter().map(|i| {
                    let source = &sources[*i];
                    let mut params = list.params.clone();
                    params.push((list.count.into(), page.to_string()));
                    params.push((list.offset.into(), source.next.to_string()));
                    async move { self.json(source.server, ask, list.endpoint, &params).await }
                }))
                .await;
                for (i, answer) in wanted.iter().zip(pages) {
                    let rows = match answer {
                        Answer::Ok(mut reply) => {
                            answered = true;
                            rows_of(&mut reply, list.outer, list.inner)
                        }
                        Answer::Refused(reply) | Answer::Failed(reply) => {
                            failed = true;
                            said_no.get_or_insert(reply);
                            Vec::new()
                        }
                        Answer::Down => {
                            failed = true;
                            Vec::new()
                        }
                    };
                    sources[*i].take(rows, page, list.short_is_last);
                }
                continue;
            }
            let Some(best) = best(&sources, list.order) else {
                break;
            };
            let Some((_, mut row)) = sources[best].rows.pop_front() else {
                break;
            };
            let server = sources[best].server;
            if self.left_out(members, server, &row) {
                continue;
            }
            if at >= offset {
                ids::mark_json(&self.servers, server, &mut row);
                out.push(row);
            }
            at += 1;
        }
        if failed && !answered {
            return Err(said_no);
        }
        if !failed {
            self.cursors
                .keep(&name, at, sources.iter().map(Source::place).collect());
        }
        Ok(out)
    }
}

fn best(sources: &[Source], order: Order) -> Option<usize> {
    let heads = sources
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.rows.front().map(|(at, row)| (i, *at, row)));
    match order {
        Order::InTurn => heads.map(|(i, _, _)| i).next(),
        Order::Turns => heads.min_by_key(|(i, at, _)| (*at, *i)).map(|(i, _, _)| i),
        Order::Up(key) => heads.min_by_key(|(i, _, row)| (key(row), *i)).map(|(i, _, _)| i),
        Order::Down(key) => heads
            .min_by_key(|(i, _, row)| (std::cmp::Reverse(key(row)), *i))
            .map(|(i, _, _)| i),
    }
}
