use domain::NotificationLevel;
use session::Notification;
use ui::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Filter {
    #[default]
    All,
    Unread,
    Errors,
}

impl Filter {
    pub(crate) const ALL: [Filter; 3] = [Filter::All, Filter::Unread, Filter::Errors];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Filter::All => t("All"),
            Filter::Unread => t("Unread"),
            Filter::Errors => t("Errors"),
        }
    }

    pub(crate) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|filter| *filter == self)
            .unwrap_or(0)
    }

    pub(crate) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub(crate) fn matches(self, notification: &Notification, unread: bool) -> bool {
        match self {
            Filter::All => true,
            Filter::Unread => unread,
            Filter::Errors => notification.level == NotificationLevel::Error,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    pub all: usize,
    pub unread: usize,
    pub errors: usize,
}

impl Counts {
    pub(crate) const fn get(self, filter: Filter) -> usize {
        match filter {
            Filter::All => self.all,
            Filter::Unread => self.unread,
            Filter::Errors => self.errors,
        }
    }
}
