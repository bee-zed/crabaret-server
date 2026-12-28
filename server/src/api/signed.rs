//! What a handler for a signed-in request gets: who asks, what they may see, and the parts of the
//! address that many handlers read.
use super::{no, Caller, Ctx};
use crate::access::Seen;
use crate::dto::Want;
use crate::http::{forbidden, invalid, missing, ok};
use crate::library::Item;
use crate::store::{User, UserData};
use crate::util::norm_id;
use crate::{dto, query};
use axum::response::Response;
use serde_json::Value;
use std::collections::HashMap;

/// Everything a handler of a signed-in request works with
pub(super) struct Signed<'a> {
    pub c: &'a Ctx<'a>,
    /// Who sends the request
    pub me: &'a Caller,
    /// Whose data is asked for: mostly the sender's own. An administrator may name somebody else.
    pub user: User,
    /// The library as that person sees it
    pub l: Seen,
    /// The extra fields the app wants with each item
    pub want: Want,
    /// What that person has watched and marked, by item id
    pub data: HashMap<String, UserData>,
    /// For long lists: where to start and how many to send
    pub start: Option<usize>,
    pub limit: Option<usize>,
}

impl<'a> Signed<'a> {
    /// Err: the answer for a request that cannot go on
    pub fn new(c: &'a Ctx<'a>) -> Result<Self, Option<Response>> {
        let me = c.me.as_ref().unwrap();
        let (app, store) = (c.app, &c.app.store);
        let q = &c.q;
        // Someone else's data is for administrators only
        let user = match q.get("userid").filter(|u| *u != "me") {
            None => me.user.clone(),
            Some(u) => {
                let Some(id) = norm_id(u) else {
                    return no(invalid("userId", u));
                };
                if id != me.user.id && !me.user.admin {
                    return no(forbidden());
                }
                match store.user(&id) {
                    Some(u) => u,
                    None => return no(missing()),
                }
            }
        };
        // An administrator who asks for somebody else gets what that person sees
        let l = if user.id == me.user.id {
            c.l.clone()
        } else {
            app.library_of(&user)
        };
        let want = Want::some(q.list("fields"));
        let data = store.all_data(&user.id);
        let start = q.num("startindex").map_err(Some)?;
        let limit = q.num("limit").map_err(Some)?;
        Ok(Self {
            c,
            me,
            user,
            l,
            want,
            data,
            start,
            limit,
        })
    }

    /// Stops the handler with "forbidden" unless the sender is an administrator
    pub fn admin(&self) -> Result<(), Option<Response>> {
        if self.me.user.admin {
            Ok(())
        } else {
            no(forbidden())
        }
    }

    /// A text field of the body that was sent
    pub fn text(&self, k: &str) -> Option<String> {
        self.c.body[k].as_str().map(String::from)
    }

    /// The answer that lists these items, or the part of them that was asked for
    pub fn list(&self, v: Vec<&Item>) -> Response {
        let (v, n, st) = query::page(v, self.start, self.limit);
        ok(dto::page(
            v.into_iter().map(|i| self.listed(i)).collect(),
            n,
            st,
        ))
    }

    /// One item as every list shows it: with the person's own marks and picture addresses
    pub fn listed(&self, i: &Item) -> Value {
        dto::item(self.c.app, &self.l, i, Some(&self.data), &self.want)
    }

    /// The item with this id, as far as the person may see it
    pub fn find(&self, id: &str) -> Result<&Item, Option<Response>> {
        match norm_id(id) {
            Some(i) => self.l.get(&i).ok_or_else(|| Some(missing())),
            None => no(invalid("itemId", id)),
        }
    }
}

/// An empty list
pub(super) fn none() -> Response {
    ok(dto::page(vec![], 0, 0))
}
